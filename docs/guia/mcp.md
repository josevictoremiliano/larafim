# Conectar o Larafim a um assistente de IA

Abra **Configurações › MCP** no Larafim para ver as ferramentas e preparar a conexão.

O acesso vem **desligado**. Ligue **Permitir acesso por MCP** nessa tela antes de conectar o
assistente; desligue quando não estiver usando. O rodapé da janela de Projetos mostra o estado
(**MCP ligado**, **MCP desligado** ou quantas chamadas e tarefas do assistente estão em andamento) e
abre essa tela com um clique. Desligar não interrompe tarefas que já começaram, como uma instalação
ou a criação de um projeto: elas terminam normalmente.

- No VS Code, selecione **Adicionar ao VS Code**. Revise a configuração no editor e confirme a instalação.
- Em outro cliente que aceita `mcpServers`, copie o JSON mostrado na tela e adicione o servidor `larafim` à configuração do cliente. Se o cliente usar outro formato, use o mesmo caminho de `command`, os `args` e as variáveis de `env`, quando presentes.

O cliente inicia `larafim-mcp.exe` no Windows (na versão da Microsoft Store, `larafim.exe --mcp`) e conversa com ele por `stdio`, a entrada e a saída do processo. Em desenvolvimento, `npm run tauri dev` prepara o executável antes de abrir o aplicativo.

Mantenha o Larafim aberto ou na bandeja para consultar o estado e executar as ferramentas da instância local. O servidor MCP encaminha as operações para o aplicativo, que gerencia os projetos e serviços. Com o aplicativo fechado, `projects_list` continua disponível pelo disco. Seu campo `online` indica a preferência salva.

**Funções disponíveis** lista as ferramentas presentes nesta versão. Você pode buscar pelo nome ou filtrar entre consultas e operações que mudam o estado. Por exemplo, `laravel_kits` consulta os kits disponíveis, `laravel_create` e `node_create` iniciam a criação de um projeto Laravel (em PHP, Go ou Rust, com `stack`) ou Node, `services_list`, `service_start` e `service_stop` consultam e controlam serviços, e `docker_status`, `docker_up` e `docker_stop` cuidam do Docker Compose de um projeto. Use `task_get` com o identificador retornado para acompanhar uma operação demorada.

Quando uma ferramenta pedir uma prévia, revise o efeito antes de aplicar usando o token retornado. Use `ui_handoff` para abrir uma tela do Larafim. Conecte apenas clientes que você autoriza a consultar os projetos e controlar o ambiente local.

- Para alterar o domínio local, a inicialização com o Windows, as pastas de projetos ou a verificação de atualizações, use `config_preview` e aplique a mesma alteração com `config_set` e o token.
- Para configurar HTTPS e a porta, use `https_configure`. `https_trust_request` abre a tela de Rede para você escolher o que fazer com o certificado. `hosts_fix` abre a tela de Projetos, onde você pode solicitar a correção do arquivo `hosts` e responder ao aviso do Windows.
- Para restaurar a cópia original do `.env`, use `project_env_undo_preview`. Depois de revisar, envie o token para `project_env_undo`. Se o arquivo ou a cópia mudar entre a prévia e a confirmação, gere uma nova prévia.
- Para vincular ou desvincular o Mailpit, use `project_mail_preview` e `project_mail_apply` com o mesmo `kind`: `mailpit` para vincular ou `none` para desvincular. Desvincular preserva o `.env` e o serviço compartilhado.
- Para configurar o armazenamento local do projeto, use `project_storage_preview` e `project_storage_apply` com o mesmo `kind`: `s3` para vincular ou `none` para desvincular. Se a prévia indicar `needs_user` por falta de credencial, inicie o S3 em **Configurações › Serviços** e gere uma nova prévia. Desvincular preserva o bucket e o `.env`.
- Para configurar Redis nas filas, use `project_queue_redis_preview` e confirme com `project_queue_connection`, usando a mesma conexão e o mesmo projeto. Ao desvincular, o Larafim restaura os valores salvos quando houver uma cópia.
- Para remover uma versão de MariaDB ou PostgreSQL ou desvincular o Redis global, use `service_remove_preview` e confirme com `service_remove`. Os dados permanecem.
- Para esvaziar um log, use `log_clear_preview` e confirme com `log_clear`. Se o arquivo tiver mudado, gere uma nova prévia.
- Para remover PHP, Node, o Go ou a CLI do Laravel, alterar o Xdebug ou editar o PATH do usuário, gere a prévia da operação e confirme com o token. A remoção de PHP inclui o `php.ini` das versões selecionadas.
- Para atualizar, use `app_update_check` e `app_update_install_preview`. A prévia mostra a versão e as tarefas em execução. Depois de confirmar, `app_update_install` inicia a atualização e avisa que o aplicativo vai reiniciar. Reconecte o cliente depois que o Larafim reabrir.

A integração está em desenvolvimento. Para ações que ainda não aparecem em **Funções disponíveis**, use a interface.
