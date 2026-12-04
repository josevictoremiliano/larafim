use std::ffi::{OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, Write};
use std::os::windows::{
    ffi::{OsStrExt, OsStringExt},
    fs::{MetadataExt, OpenOptionsExt},
    io::{AsRawHandle, FromRawHandle},
};
use std::path::{Component, Path, PathBuf, Prefix};
use std::ptr::{null, null_mut};

use windows_sys::Wdk::{
    Foundation::OBJECT_ATTRIBUTES,
    Storage::FileSystem::{
        FILE_CREATE, FILE_NON_DIRECTORY_FILE, FILE_OPEN,
        FILE_SYNCHRONOUS_IO_NONALERT, NtCreateFile,
    },
};
use windows_sys::Win32::{
    Foundation::{OBJ_CASE_INSENSITIVE, OBJ_DONT_REPARSE, RtlNtStatusToDosError, UNICODE_STRING},
    Storage::FileSystem::{
        DELETE, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_INFO,
        FILE_FLAG_BACKUP_SEMANTICS, FILE_GENERIC_READ,
        FILE_GENERIC_WRITE, FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_STANDARD_INFO,
        FILE_TRAVERSE, FileDispositionInfo, FileStandardInfo, GetFileInformationByHandleEx,
        GetFinalPathNameByHandleW,
        SYNCHRONIZE, SetFileInformationByHandle,
    },
    System::IO::IO_STATUS_BLOCK,
};

use super::{BACKUP_NAME, DiffLine, EnvChange, Error, Result, apply, env_path, validate};

const ENV_NAME: &str = ".env";
const DIRECTORY_ACCESS: u32 = FILE_TRAVERSE | FILE_READ_ATTRIBUTES;

fn unsafe_path() -> io::Error {
    io::Error::from(io::ErrorKind::InvalidInput)
}

fn open_relative(
    parent: &File,
    name: &OsStr,
    access: u32,
    disposition: u32,
    kind: u32,
) -> io::Result<File> {
    let mut units: Vec<u16> = name.encode_wide().collect();
    if units.is_empty() || units.iter().any(|unit| matches!(*unit, 0 | 47 | 58 | 92)) {
        return Err(unsafe_path());
    }
    let length = u16::try_from(units.len() * 2).map_err(|_| unsafe_path())?;
    let name = UNICODE_STRING {
        Length: length,
        MaximumLength: length,
        Buffer: units.as_mut_ptr(),
    };
    let attrs = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: parent.as_raw_handle(),
        ObjectName: &name,
        Attributes: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
        SecurityDescriptor: null(),
        SecurityQualityOfService: null(),
    };
    let mut handle = null_mut();
    let mut status = IO_STATUS_BLOCK::default();
    // SAFETY: buffers válidos durante a chamada síncrona; o nome é relativo ao handle aberto.
    let result = unsafe {
        NtCreateFile(
            &mut handle,
            access | SYNCHRONIZE,
            &attrs,
            &mut status,
            null(),
            FILE_ATTRIBUTE_NORMAL,
            FILE_SHARE_READ,
            disposition,
            kind | FILE_SYNCHRONOUS_IO_NONALERT,
            null(),
            0,
        )
    };
    if result < 0 {
        // SAFETY: traduz o valor NTSTATUS retornado pela chamada.
        return Err(io::Error::from_raw_os_error(
            unsafe { RtlNtStatusToDosError(result) } as i32,
        ));
    }
    // SAFETY: NtCreateFile transferiu um handle válido ao retornar sucesso.
    Ok(unsafe { File::from_raw_handle(handle) })
}

/// Pasta do projeto, aberta pelo caminho real.
///
/// Junções e links simbólicos no caminho do projeto são comuns (pasta de
/// projetos apontando para outro disco). O caminho é resolvido uma vez e a
/// pasta fica aberta sem compartilhamento de exclusão: enquanto o handle
/// existe, nem ela nem as pastas acima podem ser renomeadas ou trocadas. O
/// `.env` e a cópia continuam abertos relativos a esse handle e recusam
/// links (`OBJ_DONT_REPARSE`).
struct ProjectDirectory(File);

fn final_path(file: &File) -> io::Result<PathBuf> {
    let mut buffer = vec![0u16; 512];
    loop {
        // SAFETY: buffer válido com o tamanho informado; o handle está aberto.
        let length = unsafe {
            GetFinalPathNameByHandleW(file.as_raw_handle(), buffer.as_mut_ptr(), buffer.len() as u32, 0)
        } as usize;
        if length == 0 {
            return Err(io::Error::last_os_error());
        }
        if length < buffer.len() {
            buffer.truncate(length);
            return Ok(PathBuf::from(OsString::from_wide(&buffer)));
        }
        buffer.resize(length + 1, 0);
    }
}

impl ProjectDirectory {
    fn open(project: &Path) -> io::Result<Self> {
        let mut components = project.components();
        let Some(Component::Prefix(prefix)) = components.next() else {
            return Err(unsafe_path());
        };
        if !matches!(
            prefix.kind(),
            Prefix::Disk(_) | Prefix::VerbatimDisk(_) | Prefix::UNC(..) | Prefix::VerbatimUNC(..)
        ) || components.next() != Some(Component::RootDir)
            || components.any(|component| !matches!(component, Component::Normal(_)))
        {
            return Err(unsafe_path());
        }
        let real = std::fs::canonicalize(project)?;
        let directory = OpenOptions::new()
            .access_mode(DIRECTORY_ACCESS)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(&real)?;
        if !directory.metadata()?.is_dir() {
            return Err(unsafe_path());
        }
        // Se uma pasta do caminho foi trocada entre a resolução e a abertura,
        // o handle aponta para outro lugar: recusa.
        let opened = final_path(&directory)?;
        if !opened.as_os_str().eq_ignore_ascii_case(real.as_os_str()) {
            return Err(unsafe_path());
        }
        Ok(Self(directory))
    }

    fn file(&self, name: &str, access: u32, disposition: u32) -> io::Result<File> {
        let file = open_relative(
            &self.0,
            OsStr::new(name),
            access | FILE_READ_ATTRIBUTES,
            disposition,
            FILE_NON_DIRECTORY_FILE,
        )?;
        let mut info = FILE_STANDARD_INFO::default();
        // SAFETY: o handle e o buffer correspondem à classe de informação solicitada.
        let ok = unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileStandardInfo,
                (&mut info as *mut FILE_STANDARD_INFO).cast(),
                size_of::<FILE_STANDARD_INFO>() as u32,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        let metadata = file.metadata()?;
        if info.NumberOfLinks != 1
            || !metadata.is_file()
            || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        {
            return Err(unsafe_path());
        }
        Ok(file)
    }

    fn existing(&self, name: &str, access: u32) -> io::Result<Option<File>> {
        match self.file(name, access, FILE_OPEN) {
            Ok(file) => Ok(Some(file)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }
}

fn delete(file: &File) -> io::Result<()> {
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: o handle foi aberto com DELETE e o buffer corresponde a FileDispositionInfo.
    let ok = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            (&info as *const FILE_DISPOSITION_INFO).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    };
    if ok != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn overwrite(file: &mut File, bytes: &[u8]) -> io::Result<()> {
    file.rewind()?;
    file.write_all(bytes)?;
    file.set_len(bytes.len() as u64)?;
    file.sync_data()
}

pub(super) fn read(project: &Path) -> Result<String> {
    let directory = ProjectDirectory::open(project).map_err(|e| Error::io(project, e))?;
    let path = env_path(project);
    let mut text = String::new();
    if let Some(mut file) = directory
        .existing(ENV_NAME, FILE_GENERIC_READ)
        .map_err(|e| Error::io(&path, e))?
    {
        file.read_to_string(&mut text)
            .map_err(|e| Error::io(&path, e))?;
    }
    Ok(text)
}

pub(super) fn write_if_matches(
    project: &Path,
    changes: &[EnvChange],
    matches: impl FnOnce(&str, &str) -> bool,
) -> Result<Option<Vec<DiffLine>>> {
    validate(changes)?;
    let directory = ProjectDirectory::open(project).map_err(|e| Error::io(project, e))?;
    let path = env_path(project);
    let mut env = directory
        .existing(ENV_NAME, FILE_GENERIC_READ | FILE_GENERIC_WRITE)
        .map_err(|e| Error::io(&path, e))?;
    let mut text = String::new();
    if let Some(file) = &mut env {
        file.read_to_string(&mut text)
            .map_err(|e| Error::io(&path, e))?;
    }
    let (new_text, diff) = apply(&text, changes);
    if !matches(&text, &new_text) {
        return Ok(None);
    }
    if diff.is_empty() {
        return Ok(Some(diff));
    }
    let backup_path = project.join(BACKUP_NAME);
    let backup = directory
        .existing(BACKUP_NAME, FILE_GENERIC_READ)
        .map_err(|e| Error::io(&backup_path, e))?;
    if backup.is_none() && env.is_some() {
        let mut file = directory
            .file(BACKUP_NAME, FILE_GENERIC_WRITE | DELETE, FILE_CREATE)
            .map_err(|e| Error::io(&backup_path, e))?;
        if let Err(error) = file
            .write_all(text.as_bytes())
            .and_then(|()| file.sync_data())
        {
            let _ = delete(&file);
            return Err(Error::io(&backup_path, error));
        }
    }
    let mut file = match env {
        Some(file) => file,
        None => directory
            .file(ENV_NAME, FILE_GENERIC_WRITE, FILE_CREATE)
            .map_err(|e| Error::io(&path, e))?,
    };
    overwrite(&mut file, new_text.as_bytes()).map_err(|e| Error::io(&path, e))?;
    Ok(Some(diff))
}

pub fn read_backup(project: &Path) -> Result<Option<Vec<u8>>> {
    let directory = ProjectDirectory::open(project).map_err(|e| Error::io(project, e))?;
    let path = project.join(BACKUP_NAME);
    let backup = directory
        .existing(BACKUP_NAME, FILE_GENERIC_READ)
        .map_err(|e| Error::io(&path, e))?;
    backup
        .map(|mut file| {
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes)
                .map_err(|e| Error::io(&path, e))?;
            Ok(bytes)
        })
        .transpose()
}

pub fn undo_if_matches(project: &Path, matches: impl FnOnce(&[u8], &[u8]) -> bool) -> Result<bool> {
    let directory = ProjectDirectory::open(project).map_err(|e| Error::io(project, e))?;
    let backup_path = project.join(BACKUP_NAME);
    let mut backup = directory
        .existing(BACKUP_NAME, FILE_GENERIC_READ | DELETE)
        .map_err(|e| Error::io(&backup_path, e))?
        .ok_or_else(|| Error::Invalid(crate::t!("não há cópia do .env para restaurar")))?;
    let mut contents = Vec::new();
    backup
        .read_to_end(&mut contents)
        .map_err(|e| Error::io(&backup_path, e))?;
    let path = env_path(project);
    let mut env = directory
        .existing(ENV_NAME, FILE_GENERIC_READ | FILE_GENERIC_WRITE)
        .map_err(|e| Error::io(&path, e))?;
    let mut current = Vec::new();
    if let Some(file) = &mut env {
        file.read_to_end(&mut current)
            .map_err(|e| Error::io(&path, e))?;
    }
    if !matches(&current, &contents) {
        return Ok(false);
    }
    let mut file = match env {
        Some(file) => file,
        None => directory
            .file(ENV_NAME, FILE_GENERIC_WRITE, FILE_CREATE)
            .map_err(|e| Error::io(&path, e))?,
    };
    overwrite(&mut file, &contents).map_err(|e| Error::io(&path, e))?;
    delete(&backup).map_err(|e| Error::io(&backup_path, e))?;
    Ok(true)
}

pub fn has_backup(project: &Path) -> bool {
    ProjectDirectory::open(project)
        .and_then(|dir| dir.existing(BACKUP_NAME, FILE_GENERIC_READ))
        .is_ok_and(|file| file.is_some())
}
