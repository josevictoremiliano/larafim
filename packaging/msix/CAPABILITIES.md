# Larafim: restricted capabilities (Microsoft Store)

Full justification for the restricted capabilities declared in the MSIX package
([AppxManifest.xml](AppxManifest.xml)). Larafim is a free, open-source local development tool for
Windows (similar to Laravel Herd or Laragon). Source code: https://github.com/josevictoremiliano/larafim

## runFullTrust

Larafim is a free, open-source desktop developer tool for Windows (Tauri/WebView2), similar to Laravel Herd or Laragon. It installs PHP, Node.js and databases for the user's local web projects and starts them as local processes (PHP-FastCGI, MariaDB, PostgreSQL, Redis, Mailpit), plus a local HTTP gateway listening only on localhost (127.0.0.1 and ::1). This requires a full-trust Win32 process. Source code and support: https://github.com/josevictoremiliano/larafim

## unvirtualizedResources

**Why.** Larafim's purpose is to make the runtimes it installs usable from the user's own terminal (PowerShell, Windows Terminal, VS Code), which runs OUTSIDE the package. Typing "php artisan serve" or "composer install" in any terminal must reach the PHP version Larafim installed.
1. Runtimes and settings live in %LOCALAPPDATA%\Larafim. Virtualized, they would go to the package's private LocalCache folder, which the terminal and the PHP/Composer processes it starts cannot see.
2. Only if the user turns on "Shortcuts in PATH" (off by default, Settings > Terminal), Larafim adds ONE folder, %LOCALAPPDATA%\Larafim\bin, to the user's PATH in HKCU\Environment, and removes it when turned off. Virtualized, this write is only visible inside the package, so terminals never find php/composer/node.

**Alternatives evaluated.** Keeping data in the package's private folder (terminal cannot see it); app execution aliases for php/node (processes run inside the package, so Composer and npm global caches/packages go to a virtualized location that differs from what every other tool uses); asking users to edit PATH by hand (error-prone).

**Least privilege.** Unvirtualized writes go only to: %LOCALAPPDATA%\Larafim\ (runtimes, settings, logs, local databases) and the "Path" value of HKCU\Environment (adding/removing exactly %LOCALAPPDATA%\Larafim\bin, every other entry preserved). Two more optional, user-initiated writes, both off by default and undone from the same screen: the "Larafim" value of HKCU\Software\Microsoft\Windows\CurrentVersion\Run ("Start with Windows"), and Larafim's local HTTPS certificate authority in the current user's Trusted Root store (only after the user clicks "Trust" and confirms the Windows security prompt; the CA is name-constrained to `.localhost`). No HKLM keys, no system PATH, no Windows services.

**Safeguards.** PATH change is opt-in and reversible from the same switch; user projects are never modified without confirmation; all input from projects and downloads is validated (HTTPS + SHA-256 for downloads), covered by automated tests with malicious input. No telemetry. Privacy: https://github.com/josevictoremiliano/larafim/blob/main/PRIVACY.md

**Support.** https://github.com/josevictoremiliano/larafim/issues

**Assurance.** I confirm this capability is used only for the purposes above and that Larafim writes, through it, only to the locations listed above.

## No elevation

The Store package does **not** declare `allowElevation` and never asks for administrator rights. Each
local project opens at `http://<project>.localhost`: browsers and curl resolve `*.localhost` to this
computer by themselves, so the Windows hosts file is neither read nor written.
