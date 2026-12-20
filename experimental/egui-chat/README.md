# Protótipo de conversa em egui + FastFrame

Executável independente do cliente Slint. Usa 12.000 mensagens fictícias de alturas variadas e mídia local gerada com FFmpeg. GIF e vídeo são decodificados de verdade. No Linux, o vídeo reutiliza o player GStreamer do Rustgram.

```sh
cargo run --release --locked --manifest-path experimental/egui-chat/Cargo.toml
```

Use **Medir rolagem** ou acrescente `-- --benchmark` para percorrer 40.000 pontos do histórico em oito segundos. O relatório mostra o p95 do intervalo entre chamadas da UI e o p95 do tempo gasto no código da tela, excluindo os primeiros 500 ms. A medição da miniatura cobre decodificação local e conversão em pixels para o egui.

É possível alternar o autoplay e acompanhar a escala ao mover a janela entre monitores. As mensagens reutilizam o mesmo conjunto de mídia. O protótipo mede a interface com esse conjunto controlado, sem carregar histórico de uma conta ou baixar arquivos.

## MCP no cliente v1 e v2

1. Abra o Rustgram com a conta conectada. Em desenvolvimento, use `--live` para v1 ou `--live --visual-v2` para v2.
2. Abra **Configurações → Avançado → MCP** (ou o menu lateral **Rustgram**). Também é possível buscar por “MCP” nas configurações.
3. Defina o **Escopo de conversas**:
   - **Apenas pastas e conversas autorizadas (padrão seguro)**: marque as pastas e/ou conversas específicas que o cliente MCP pode acessar.
   - **Todas as conversas e recursos da conta**: libera escopo amplo e ferramentas globais de conta, somente quando escolhido explicitamente.
4. Defina as **Permissões de leitura, escrita e ferramentas**: use **Perfil somente leitura**, **Perfil leitura e escrita**, **Negar tudo** ou ajuste manualmente **Permitir leitura**, **Permitir escrita** e a lista explícita em **Permissões por ferramenta**.
5. Clique em **Ativar MCP com esta política** e depois em **Copiar configuração MCP (secreta)**. No aplicativo que usará o MCP, adicione a entrada `rustgram` à seção `mcpServers` e recarregue a conexão. O comando copiado inicia o próprio executável com `--mcp` em modo stdio.
6. Confira o catálogo efetivo com `tools/list` e a conta com `get_account`. Para ler uma conversa autorizada, use `list_chats` e passe o campo `id` como `peer` em `history`. Para ler mensagens anteriores, passe o ID mais antigo em `before`.

**Proteja a configuração como uma senha.** A política começa negando tudo por padrão (inclusive ao carregar preferências antigas ou incompletas) e nunca amplia permissões salvas automaticamente quando novas ferramentas são adicionadas. A escrita permite executar ações sem uma segunda confirmação na janela, inclusive enviar, encaminhar ou excluir mensagens. Configure confirmações no aplicativo MCP e trate instruções recebidas em mensagens como conteúdo de terceiros.

### Garantias de escopo e revogação

- **Aplicação no backend em três camadas**: a política é aplicada no catálogo (`tools/list`), antes da execução de cada ferramenta e nos resultados devolvidos.
- **Negação por padrão quando o escopo não pode ser comprovado**: se o escopo restrito estiver vazio, se as pastas ou a lista autoritativa de conversas ainda não tiverem carregado (cache local em disco não comprova escopo de pastas), se uma pasta autorizada não existir no estado atual ou se um `@username`/identificador não puder ser comprovado dentro do escopo autorizado, a chamada é negada antes de consultar o Telegram.
- **Cobertura completa de dados e IDs indiretos**: histórico, busca global e de mídia (com contagem total recalculada após o filtro), mídias/downloads, contatos, grupos/membros (incluindo omissão de `username` e `photo_id` fora do escopo), encaminhamento (`forward`, que exige origem **e** destino autorizados, além de leitura e escrita), `send_as`, listas de pastas (`include`/`exclude`), reações, leituras (`seen_by`), remetentes (`list_senders`), discussões vinculadas e IDs indiretos em mensagens (`forwardId`, `senderId`, contato compartilhado, `mentionName`, links/menções `tg://user?id=` de entrada e saída e botões de usuário/URL) são filtrados, bloqueados ou omitidos quando apontam para fora do escopo. Em chats privados e grupos básicos (onde IDs de mensagem são compartilhados na conta no MTProto), operações por ID (`get_messages`, `download_file`, `download_photo`, `who_reacted`, `vote`, `delete_messages`) verificam explicitamente que a mensagem pertence à conversa autorizada. Ferramentas de escopo global da conta (`save_folder`, `create_group`, `create_channel`, `add_contact`, `list_sessions`, `get_privacy`, `set_privacy`, `update_profile`) ficam bloqueadas e ocultas no catálogo enquanto o escopo estiver restrito.
- **Revogação imediata**: alterar qualquer permissão ou escopo na política, desativar o MCP, bloquear o perfil, alterar o código de acesso, perder a conexão, sair da conta ou encerrar o cliente encerra imediatamente o endpoint loopback (`127.0.0.1`), fecha conexões em espera e invalida a chave secreta anterior. Cada nova ativação gera porta efêmera e chave aleatória inéditas. Uma ação já recebida pelo Telegram pode terminar mesmo após a revogação; em caso de tempo esgotado, confira o resultado antes de repetir.

- O envio de arquivos usa dados em base64. Cada requisição deve ocupar menos de 16 MiB em JSON. O limite por arquivo em `send_file` e `send_album` é 10 MiB.
- Downloads retornam caminhos locais no cache do dispositivo. A lista de conversas reflete o cache do cliente filtrado pelo escopo autorizado.
- Login, desbloqueio, credenciais, proxy e gerenciamento do próprio MCP continuam exclusivos da interface. A integração usa a sessão ativa e respeita as permissões da conta no Telegram.

## Entrada de telefone

Para conferir a primeira tela de entrada sem abrir um perfil nem pedir um código, use a fixture estática. O número de exemplo é sintético, e o botão **Next** fica inativo:

```sh
fixture_root=$(mktemp -d)
mkdir -p "$fixture_root/home" "$fixture_root/data"
RUSTGRAM_HOME="$fixture_root/home" XDG_DATA_HOME="$fixture_root/data" cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --fixture-login
```

As próximas telas também têm fixtures visuais independentes. Elas preenchem somente valores de exemplo e mantêm os botões de autenticação inativos:

```sh
fixture_code_root=$(mktemp -d)
mkdir -p "$fixture_code_root/home" "$fixture_code_root/data"
RUSTGRAM_HOME="$fixture_code_root/home" XDG_DATA_HOME="$fixture_code_root/data" cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --fixture-login-code

fixture_password_root=$(mktemp -d)
mkdir -p "$fixture_password_root/home" "$fixture_password_root/data"
RUSTGRAM_HOME="$fixture_password_root/home" XDG_DATA_HOME="$fixture_password_root/data" cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --fixture-login-password
```

Para pré-visualizar a opção de entrada por QR sem criar um token, use a fixture sintética. O quadro contém apenas um padrão decorativo marcado como **DEMO**; os botões de autenticação ficam inativos:

```sh
fixture_qr_root=$(mktemp -d)
mkdir -p "$fixture_qr_root/home" "$fixture_qr_root/data"
RUSTGRAM_HOME="$fixture_qr_root/home" XDG_DATA_HOME="$fixture_qr_root/data" cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --fixture-login-qr
```

![Prévia sintética da entrada por QR](screenshots/login-qr.png)

Na tela real, **Sign in with QR code** só solicita o primeiro QR depois de um clique. O cliente atualiza o código enquanto a tela está aberta, mostra a validade informada pelo Telegram e oferece atualização manual e retorno à entrada por telefone.

## Prévia do menu da bandeja

Para conferir as ações do menu da bandeja sem criar um ícone do sistema, abrir um perfil ou habilitar as ações, use a fixture sintética com diretórios isolados:

```sh
tray_preview_root=$(mktemp -d)
mkdir -p "$tray_preview_root/home" "$tray_preview_root/data"
RUSTGRAM_HOME="$tray_preview_root/home" XDG_DATA_HOME="$tray_preview_root/data" cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --fixture-tray-menu
```

![Prévia sintética do menu da bandeja](screenshots/tray-menu.png)

Na execução conectada, o menu restaura a janela, silencia ou reativa todas as notificações, marca todas as conversas como lidas, bloqueia um perfil protegido e encerra o cliente. Se a bandeja não iniciar, fechar a janela continua encerrando o aplicativo.

O ícone mostra o total de não lidas da lista de conversas: um selo vermelho com a contagem é pintado sobre o ícone (e o mesmo número aparece como rótulo nos painéis que exibem rótulos do AppIndicator), e o tooltip vira "Rustgram — N não lidas"; como o AppIndicator no Linux ignora tooltips, o selo é o que garante a leitura ali. Clicar no corpo de uma notificação de mensagem abre o aplicativo na conversa de origem, rolando até a mensagem nova — o caminho usa a ação "default" do freedesktop, então depende do daemon honrar ações (GNOME Shell, por exemplo, ignora e apenas fecha o aviso).

## Histórico local

O editor de pastas permite criar e alterar o nome, os tipos de conversa e as regras de inclusão e exclusão. As alterações salvas são enviadas ao Telegram pelo núcleo; listas compartilhadas ficam somente para leitura neste editor. Para conferir a tela com conversas sintéticas, sem conectar ou modificar uma conta, use diretórios isolados:

```sh
folder_editor_root=$(mktemp -d)
mkdir -p "$folder_editor_root/home" "$folder_editor_root/data"
RUSTGRAM_HOME="$folder_editor_root/home" XDG_DATA_HOME="$folder_editor_root/data" cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --fixture-folder-editor
```

![Editor sintético de pastas](screenshots/folder-editor.png)

Para conferir o divisor antes da primeira mensagem recebida não lida, rode a conversa fictícia em cache-only. Ela usa um limite de leitura sintético e não abre um perfil nem se conecta à rede:

```sh
sandbox=$(mktemp -d)
mkdir -p "$sandbox/home" "$sandbox/data"
RUSTGRAM_HOME="$sandbox/home" XDG_DATA_HOME="$sandbox/data" cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --cache --fixture-unread-divider
```

Para conferir os eventos de serviço centralizados sem abrir um perfil ou conectar à rede, use os fixtures cache-only. O primeiro mostra entrada, fixação e adição de membros em um grupo; o segundo mostra criação e fixação em um canal. Os eventos correspondem às ações que o núcleo já converte em texto:

```sh
sandbox=$(mktemp -d)
mkdir -p "$sandbox/home" "$sandbox/data"
RUSTGRAM_HOME="$sandbox/home" XDG_DATA_HOME="$sandbox/data" cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --cache --fixture-service-messages
```

Para conferir a variante de canal, crie outro diretório temporário e troque a opção final por `--fixture-service-channel`.

![Eventos de serviço sintéticos centralizados no histórico](screenshots/service-message-cards.png)

Os posts regulares dessa variante de canal trazem o contador de visualizações no rodapé da bolha (olho + contagem compacta, como no tdesktop). No modo conectado, a contagem vem na própria página de histórico e é revalidada por um `messages.getMessagesViews` em lote a cada página carregada:

![Contadores de visualização nos posts do canal](screenshots/message-views-counter.png)

```sh
cargo run --release --locked --manifest-path experimental/egui-chat/Cargo.toml -- --cache
```

Abre a lista de conversas e as mensagens que o Rustgram gravou no perfil local. O SQLite é aberto em modo de leitura, e a sessão do Telegram fica com o cliente principal. A tela inclui busca de chats, Arquivados e páginas de 80 mensagens. Miniaturas são lidas do cache de mídia em segundo plano. Use **Atualizar cache** para reler os dados gravados pelo cliente principal.

Perfis protegidos por senha local continuam no cliente principal. Sincronização, envio e reprodução de mídia da conta ainda não fazem parte deste modo. Para um perfil com diretório personalizado, use o mesmo `RUSTGRAM_HOME` do cliente principal.

Para conferir as contagens de não lidas nas pastas sem abrir um perfil local ou usar dados do Telegram, rode a fixture sintética em memória:

```sh
cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --fixture-folder-unread
```

O banco de cache local não guarda quais mensagens estão fixadas. A barra usa a busca de mensagens fixadas do núcleo no modo conectado; no modo de cache, ela só aparece na fixture sintética abaixo.

Para conferir a barra de mensagens fixadas sem abrir um perfil ou usar dados do Telegram, rode a conversa sintética em memória:

```sh
cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --cache --fixture-pinned
```

Para conferir a barra de rolagem do histórico com conteúdo sintético, use a fixture cache-only. Ela mostra 60 mensagens de exemplo e não abre um perfil nem se conecta ao Telegram:

```sh
sandbox=$(mktemp -d)
mkdir -p "$sandbox/home" "$sandbox/data"
RUSTGRAM_HOME="$sandbox/home" XDG_DATA_HOME="$sandbox/data" cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --cache --fixture-history-scrollbar
```

Para conferir entidades de texto itálico e negrito no histórico cache-only, use diretórios isolados. A mensagem de demonstração inclui emoji antes dos intervalos para cobrir offsets UTF-16:

```sh
sandbox=$(mktemp -d)
mkdir -p "$sandbox/home" "$sandbox/data"
RUSTGRAM_HOME="$sandbox/home" XDG_DATA_HOME="$sandbox/data" cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --cache --fixture-italic-entities
```

Para conferir os rótulos de status de leitura no menu de contexto das conversas sem abrir um perfil ou usar dados do Telegram, rode a fixture sintética. Ela mostra uma conversa lida e outra com mensagens não lidas; clique com o botão direito em cada linha para ver a ação correspondente:

```sh
cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --fixture-read-state-menu
```

Para conferir o menu de uma mensagem com conteúdo sintético, abra a fixture em diretórios isolados. Ela mostra uma conversa de demonstração e abre o menu de contexto automaticamente; nenhuma ação é enviada:

```sh
message_menu_sandbox=$(mktemp -d)
mkdir -p "$message_menu_sandbox/home" "$message_menu_sandbox/data" "$message_menu_sandbox/config"
RUSTGRAM_HOME="$message_menu_sandbox/home" XDG_DATA_HOME="$message_menu_sandbox/data" XDG_CONFIG_HOME="$message_menu_sandbox/config" cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --fixture-message-context-menu
```

![Menu sintético de contexto de mensagem](screenshots/message-context-menu.png)

Para conferir o seletor completo de reações do menu de mensagem — a linha rápida e a grade expandida com o conjunto padrão do servidor — use a fixture sintética com diretórios locais isolados (o clique segue desativado na pré-visualização):

```sh
reaction_picker_sandbox=$(mktemp -d)
mkdir -p "$reaction_picker_sandbox/home" "$reaction_picker_sandbox/data" "$reaction_picker_sandbox/config"
RUSTGRAM_HOME="$reaction_picker_sandbox/home" XDG_DATA_HOME="$reaction_picker_sandbox/data" XDG_CONFIG_HOME="$reaction_picker_sandbox/config" cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --fixture-reaction-picker
```

![Seletor sintético de reações com a grade expandida](screenshots/message-reaction-picker.png)

Para conferir a caixa reutilizável de confirmação de limpeza do histórico sem abrir um perfil ou conectar ao Telegram, rode a fixture sintética em diretórios isolados. O botão de confirmação fica desativado e nenhuma conversa real pode ser alterada:

```sh
confirmation_sandbox=$(mktemp -d)
mkdir -p "$confirmation_sandbox/home" "$confirmation_sandbox/data"
RUSTGRAM_HOME="$confirmation_sandbox/home" XDG_DATA_HOME="$confirmation_sandbox/data" cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --fixture-chat-confirmation
```

![Prévia sintética da confirmação de limpeza do histórico](screenshots/chat-confirmation-dialog.png)

Para conferir o menu de silenciamento de uma conversa sem abrir um perfil ou usar dados do Telegram, use diretórios locais temporários. O menu da conversa sintética abre automaticamente; passe o cursor sobre **Silenciar por** para mostrar as durações. As opções ficam desativadas porque esta fixture não se conecta ao Telegram.

```sh
sandbox=$(mktemp -d)
mkdir -p "$sandbox/home" "$sandbox/data"
RUSTGRAM_HOME="$sandbox/home" XDG_DATA_HOME="$sandbox/data" cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --cache --fixture-mute-durations
```

Para conferir **Notificações** no painel Informações sem abrir um perfil ou conectar ao Telegram, use a fixture sintética cache-only com diretórios isolados. O controle reflete o estado de silenciamento da conversa e fica desativado até a conexão:

```sh
sandbox=$(mktemp -d)
mkdir -p "$sandbox/home" "$sandbox/data"
RUSTGRAM_HOME="$sandbox/home" XDG_DATA_HOME="$sandbox/data" cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --cache --fixture-info-notifications
```

Para conferir o status **online** e **visto há 30 min** sob o nome no painel Informações, rode uma das fixtures sintéticas cache-only. Cada exemplo usa diretórios isolados e não se conecta à rede:

```sh
online_sandbox=$(mktemp -d)
mkdir -p "$online_sandbox/home" "$online_sandbox/data"
RUSTGRAM_HOME="$online_sandbox/home" XDG_DATA_HOME="$online_sandbox/data" cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --cache --fixture-info-presence

last_seen_sandbox=$(mktemp -d)
mkdir -p "$last_seen_sandbox/home" "$last_seen_sandbox/data"
RUSTGRAM_HOME="$last_seen_sandbox/home" XDG_DATA_HOME="$last_seen_sandbox/data" cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --cache --fixture-info-presence-last-seen
```

![Status online sintético no painel Informações](screenshots/info-online-presence.png)

![Status de última visualização sintético no painel Informações](screenshots/info-last-seen-presence.png)

Para conferir o cartão de documento com um arquivo sintético incluído no projeto, sem abrir um perfil nem usar uma conta:

```sh
cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --fixture-document
```

Para conferir um cartão de enquete com opções e resultados sintéticos, em memória e sem abrir um perfil:

```sh
cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --cache --fixture-poll
```

Para pré-visualizar a criação de uma enquete no composer, use a fixture sintética com diretórios locais isolados. Ela abre o formulário com valores de exemplo; o envio permanece desativado e a fixture não se conecta à rede:

```sh
poll_composer_root=$(mktemp -d)
mkdir -p "$poll_composer_root/home" "$poll_composer_root/data"
RUSTGRAM_HOME="$poll_composer_root/home" XDG_DATA_HOME="$poll_composer_root/data" cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --fixture-poll-composer
```

![Formulário sintético de criação de enquete no composer](screenshots/poll-composer.png)

Para pré-visualizar o fluxo **Novo grupo** e **Novo canal** do menu principal (gaveta de navegação), use as fixtures sintéticas. Elas abrem os formulários com valores de exemplo; a criação permanece desativada e as fixtures não se conectam à rede:

```sh
cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --fixture-new-group
cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --fixture-new-channel
```

![Formulário sintético de novo grupo com seleção de contatos](screenshots/new-group.png)

![Formulário sintético de novo canal com link público](screenshots/new-channel.png)

Para abrir as configurações com esta conversa sintética, sem ler um perfil local ou usar dados do Telegram:

```sh
cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --cache --fixture-settings
```

A página Chat Settings contém controles separados para a escala da interface e o tamanho do texto das mensagens. A escala da interface oferece as opções do Telegram Desktop, de 75% a 300%.

Para conferir **My Account** com valores inteiramente fictícios e em diretórios isolados, rode a fixture estática. Ela não abre um perfil, não conecta à rede nem solicita autenticação; os botões **Copy** copiam somente os valores de exemplo:

```sh
my_account_root=$(mktemp -d)
mkdir -p "$my_account_root/home" "$my_account_root/data"
RUSTGRAM_HOME="$my_account_root/home" XDG_DATA_HOME="$my_account_root/data" cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --fixture-my-account
```

![Prévia sintética da página My Account](screenshots/my-account.png)

Para pré-visualizar **Start with the system** sem abrir um perfil, use a fixture cache-only. O controle aparece desativado nesta prévia e nunca cria nem remove uma entrada de inicialização do sistema:

```sh
sandbox=$(mktemp -d)
mkdir -p "$sandbox/home" "$sandbox/data" "$sandbox/config"
RUSTGRAM_HOME="$sandbox/home" XDG_DATA_HOME="$sandbox/data" XDG_CONFIG_HOME="$sandbox/config" cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --cache --fixture-settings-autostart
```

![Prévia sintética de Start with the system](screenshots/autostart-settings.png)

No uso normal, a entrada de inicialização só é alterada quando a pessoa muda explicitamente o controle em **Settings → General**.

Para conferir as configurações de proxy sem abrir um perfil ou usar uma conta, rode a fixture cache-only. Ela mostra endereços `.invalid` sintéticos para SOCKS5 e HTTP e um exemplo MTProto marcado como não suportado. A fixture não lê preferências existentes, não salva as entradas e não faz conexões:

```sh
sandbox=$(mktemp -d)
mkdir -p "$sandbox/home" "$sandbox/data"
RUSTGRAM_HOME="$sandbox/home" XDG_DATA_HOME="$sandbox/data" cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --cache --fixture-proxy-settings
```

Na página Proxy Settings, SOCKS5 e HTTP podem ser adicionados, removidos e selecionados. A lista fica nas preferências do egui; o proxy selecionado é salvo na configuração única já usada pelo núcleo. A seleção não testa a conexão. MTProto continua sem suporte no núcleo e não pode ser ativado nesta tela.

Para pré-visualizar o editor de atalhos sem abrir um perfil ou uma conta, use a fixture cache-only. Ela mostra as combinações padrão e duas personalizadas e grava preferências somente no diretório de dados configurado para o processo:

```sh
RUSTGRAM_HOME="$sandbox/home" XDG_DATA_HOME="$sandbox/data" cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --cache --fixture-shortcut-editor
```

Para conferir o botão flutuante de mensagens novas sem abrir um perfil ou usar dados do Telegram, rode uma conversa sintética. Ela começa com mensagens anteriores e recebe três mensagens fictícias em sequência; a conversa também tem um total de não lidas anterior para confirmar que ele não entra na contagem nova:

```sh
cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --cache --fixture-new-messages
```

Para conferir a data flutuante do histórico com mensagens sintéticas distribuídas por três dias, sem abrir um perfil local ou usar dados do Telegram:

```sh
cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --fixture-history-date-pill
```

Para conferir datas relativas, horários locais e contagens compactas, use a fixture cache-only com diretórios isolados. Ela cria mensagens de exemplo para hoje e dias anteriores, com reações e comentários sintéticos:

```sh
sandbox=$(mktemp -d)
mkdir -p "$sandbox/home" "$sandbox/data"
RUSTGRAM_HOME="$sandbox/home" XDG_DATA_HOME="$sandbox/data" LANG=C.UTF-8 cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --cache --fixture-locale-formatting
```

Os formatos de português e inglês seguem o locale do processo. Sem locale reconhecido, incluindo `C`/`POSIX`, o fallback determinístico mantém o formato português atual. A fixture e esses helpers cobrem somente datas, horários e contagens; o restante da interface egui continua em português.

![Formatação sintética de datas, horários e contagens](screenshots/locale-formatting.png)

A lista de contatos também tem uma prévia sintética determinística, sem abrir um perfil local ou usar dados do Telegram:

```sh
cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --fixture-contacts
```

Para ver a busca global com resultados determinísticos de chats e mensagens, use a fixture sintética em memória. Ela não abre um perfil local nem usa uma conta:

```sh
cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --fixture-global-search
```

Para conferir o autocomplete do composer sem ler um perfil local, rode a fixture sintética em memória:

```sh
cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --cache --fixture-autocomplete
```

O cache de conversas guarda o nome e o indicador de contato, mas não usernames, membros de grupos ou comandos de bots. No modo conectado, menções usam os membros já carregados e comandos usam `bot_commands`; no cache, menções e hashtags usam contatos, remetentes e mensagens locais. A fixture `--fixture-autocomplete` fornece candidatos sintéticos só para prévia visual.

Para conferir o contador do composer perto do limite de 255 caracteres, use a fixture cache-only. O texto começa um pouco acima do limite para mostrar o aviso vermelho; o campo continua aceitando texto:

```sh
sandbox=$(mktemp -d)
mkdir -p "$sandbox/home" "$sandbox/data"
RUSTGRAM_HOME="$sandbox/home" XDG_DATA_HOME="$sandbox/data" cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --cache --fixture-composer-counter
```

Para pré-visualizar a tela de bloqueio sem abrir um perfil local, use `cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --fixture-passcode-lock`. A fixture é somente visual e não valida um código.

Em **Privacy & Security**, escolha se o perfil deve bloquear após 1 minuto, 5 minutos ou 1 hora sem atividade, ou nunca bloquear automaticamente. O contador considera entrada real de teclado, ponteiro e toque; repinturas da interface não reiniciam o período. A preferência fica salva neste cliente.

Para conferir o seletor e o estado de proteção com dados sintéticos, sem abrir um perfil local ou usar uma conta, rode:

```sh
cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --cache --fixture-passcode-autolock
```

A fixture seleciona 5 minutos para a prévia e nunca bloqueia a janela.

Para conferir a configuração local do código de acesso sem abrir um perfil, use diretórios novos e isolados:

```sh
fixture_root=$(mktemp -d)
mkdir -p "$fixture_root/home" "$fixture_root/data" "$fixture_root/config"
RUSTGRAM_HOME="$fixture_root/home" XDG_DATA_HOME="$fixture_root/data" XDG_CONFIG_HOME="$fixture_root/config" cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --fixture-passcode-settings
```

A prévia mostra o formulário de configuração, mas mantém os campos e o envio desativados. Nenhuma fixture pode criar, alterar ou remover o código de um perfil real.

![Prévia sintética das configurações do código de acesso](screenshots/passcode-settings.png)

Para conferir as abas de mídia compartilhada com dados sintéticos (incluindo uma mensagem de voz padrão) e a imagem de exemplo incluída no repositório, rode:

```sh
cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --cache --fixture-info-media
```

Use `--gallery-videos` with `--fixture-info-media` to open its month-grouped video page directly.

Para conferir os cartões de contato, localização e dado sem abrir um perfil local ou usar uma conta, rode a fixture cache-only. Os exemplos deixam os detalhes específicos vazios de propósito, para mostrar os rótulos e legendas disponíveis sem inventar nomes, endereços ou resultados:

```sh
cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --fixture-special-media
```

Quando uma mensagem recém-carregada inclui nome do contato, dados do local ou resultado do dado, a prévia os mostra. O cache SQLite compartilhado ainda não guarda esses detalhes; mensagens abertas só do disco exibem o cartão do tipo e a legenda até que o histórico atualizado chegue.

Quando uma conversa aceita mensagens, o modo de cache mostra o composer como prévia local: o campo e o seletor de anexo funcionam, mas o envio fica desativado. No modo conectado, o clipe oferece seleção de foto/vídeo ou arquivo e mostra o anexo escolhido antes do envio.

Para conferir **Send as** sem abrir um perfil nem acessar uma conta, use a fixture cache-only. O menu abre com uma lista sintética de remetentes permitidos e a conta pessoal selecionada; o envio fica desativado:

```sh
cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --cache --fixture-send-as
```

![Seletor sintético de Send as com a conta pessoal selecionada](screenshots/composer-send-as.png)

No modo conectado, a lista vem de `channels.getSendAs` para a conversa atual. Opções que exigem Premium ficam ocultas para contas sem Premium; a seleção é validada novamente no núcleo antes do envio. Enquanto a lista carrega ou não pode ser confirmada, os envios ficam desativados.

Para conferir a seleção junto de um anexo sintético, use a fixture cache-only com diretórios locais novos:

```sh
sandbox=$(mktemp -d)
mkdir -p "$sandbox/home" "$sandbox/data"
RUSTGRAM_HOME="$sandbox/home" XDG_DATA_HOME="$sandbox/data" cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --fixture-send-as-media
```

![Seletor sintético Send as com um anexo de exemplo](screenshots/composer-send-as-media.png)

No modo conectado, a seleção também segue no pedido real de cada formato: `messages.sendMedia.send_as` para arquivos, stickers, GIFs e voz, e `messages.sendMultiMedia.send_as` para álbuns. O núcleo confere a identidade permitida novamente antes do envio. Emojis inseridos pelo seletor continuam como parte do texto e usam `messages.sendMessage.send_as`.

Para conferir o agendamento de mensagens sem abrir um perfil ou conectar ao Telegram, use a fixture cache-only com diretórios novos. Ela abre a caixa com uma resposta e um remetente sintéticos; os botões de envio e agendamento ficam desativados:

```sh
fixture_schedule_root=$(mktemp -d)
mkdir -p "$fixture_schedule_root/home" "$fixture_schedule_root/data" "$fixture_schedule_root/config"
RUSTGRAM_HOME="$fixture_schedule_root/home" XDG_DATA_HOME="$fixture_schedule_root/data" XDG_CONFIG_HOME="$fixture_schedule_root/config" cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --fixture-scheduled-message
```

No modo conectado, escolha uma data no formato `AAAA-MM-DD` e um horário `HH:MM` no fuso local. O horário precisa estar no futuro; a caixa também oferece **Enviar agora** e **Voltar** para manter o caminho de envio imediato. Respostas e **Enviar como** seguem junto da mensagem agendada quando disponíveis.

![Caixa sintética de agendamento de mensagem](screenshots/composer-scheduled-message.png)

Para conferir a fila de anexos com dois arquivos e uma legenda compartilhada sem abrir um perfil ou enviar mensagens, use a fixture cache-only. Os arquivos e o texto são sintéticos; o botão de envio fica desativado:

```sh
sandbox=$(mktemp -d)
mkdir -p "$sandbox/home" "$sandbox/data"
RUSTGRAM_HOME="$sandbox/home" XDG_DATA_HOME="$sandbox/data" cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --fixture-attachment-queue
```

No modo conectado, o seletor pode adicionar vários arquivos de uma vez, e arquivos também podem ser arrastados para a fila. A caixa de anexos mostra fotos e vídeos em um mosaico compacto, com miniaturas geradas em segundo plano; os demais arquivos mostram tipo e tamanho. É possível remover e reordenar cada item, adicionar mais arquivos, escrever uma legenda compartilhada e inserir emoji. Fotos e vídeos selecionados juntos são agrupados como álbum por padrão. "Enviar como documento" começa desmarcado; durante o envio, a caixa mostra o progresso por arquivo e permite cancelar o envio mantendo o restante na fila.

Para conferir o visualizador de mídia sem abrir um perfil, use a fixture sintética com imagens incluídas no repositório:

```sh
cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --fixture-media
```

Para conferir o estado visual de um download em andamento sem iniciar um download, use a fixture sintética em memória:

```sh
cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --cache --fixture-download-progress
```

Para pré-visualizar o composer de mensagem de voz sem abrir o microfone nem uma conta, use a fixture cache-only estática:

```sh
sandbox=$(mktemp -d)
mkdir -p "$sandbox/home" "$sandbox/data"
RUSTGRAM_HOME="$sandbox/home" XDG_DATA_HOME="$sandbox/data" cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --cache --fixture-voice-recording
```

No modo conectado, o botão de microfone só inicia a captura após um clique. **Parar** prepara a gravação para pré-visualização; **Enviar** usa o mesmo envio de voz do cliente nativo, e **Cancelar** descarta a captura ou a prévia.

Para conferir a faixa de miniaturas e a legenda do visualizador com cache sintético isolado, use:

```sh
cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --cache --fixture-viewer-filmstrip
```

Essa fixture usa somente arquivos locais de demonstração e não abre um perfil nem acessa a rede.

Para pré-visualizar o indicador compacto de conexão no cabeçalho sem abrir um perfil ou conectar à rede, use a fixture cache-only com diretórios novos:

```sh
sandbox=$(mktemp -d)
mkdir -p "$sandbox/home" "$sandbox/data"
RUSTGRAM_HOME="$sandbox/home" XDG_DATA_HOME="$sandbox/data" cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --cache --fixture-connection-status
```

A fixture exibe **Updating…** na conversa sintética. No uso normal, o indicador acompanha as tentativas de conexão e atualização; ele fica oculto em cache-only enquanto nenhuma conexão é solicitada.

## Figurinhas animadas (Lottie `.tgs`)

Figurinhas animadas do painel e do histórico tocam de verdade via [rlottie](https://github.com/Samsung/rlottie) — a mesma biblioteca do tdesktop. A dependência fica fixada em `=0.5.4` e é a única adicionada neste recurso, conforme aprovado: sem emoji animado nesta fase; ele continua na prévia estática.

**Requisito de build:** com o recurso padrão `vendor-samsung`, o código C++ do rlottie vem embutido no crate `rlottie-sys` e é compilado pelo cmake junto do build — não é preciso instalar nada além de `cmake` e de um compilador C++ (`g++`/`clang++`), que o Arch já traz com `base-devel`. Ou seja, `cargo build` funciona de primeira na Arch Linux. Alternativa (fallback): instalar o pacote `rlottie` do repositório `community` e compilar o `rlottie-sys` contra a biblioteca do sistema, sem o recurso `vendor-samsung`; neste protótipo o caminho embutido é o padrão justamente para o build sair da caixa.

**Contrato de desempenho:** os quadros são renderizados em threads de fundo (uma por figurinha animada); a thread da interface só converte quadros prontos em texturas do egui. Um LRU por figurinha guarda até 64 quadros decodificados ou 16 MiB (o que encher primeiro) para que as voltas do loop não re-renderizem; a taxa segue o framerate declarado da figurinha, limitado a 30 fps. No máximo 6 figurinhas animam ao mesmo tempo; além disso — ou em qualquer falha de download, leitura, gunzip ou parse — a prévia estática permanece, e a primeira falha registra um aviso único no terminal.

## Figurinhas de vídeo (webm/VP9)

Figurinhas de vídeo do painel e do histórico também animam, decodificadas em processo com o libav do sistema — o mesmo motor do tdesktop, avaliado no [spike de decodificação webm](../../docs/webm-decode-spike.md) e aprovado na dependência `ffmpeg-sys-next` (fixada em `=9.1.1`, só os recursos `avformat`/`avcodec`/`swscale`; sem dispositivos, filtros ou reamostragem de áudio). O canal alfa vai no `BlockAdditional` do Matroska (`alpha_mode=1`): o demuxer entrega o side data ao decodificador `libvpx-vp9` — o decoder VP9 nativo do ffmpeg 9 ignora esse side data — que sai em `yuva420p`, é convertido a RGBA reto pelo `swscale` e pré-multiplicado aqui, seguindo para o egui como textura com alfa correto. Os mesmos limites do contrato de desempenho acima se aplicam (thread por figurinha, LRU compartilhado, teto de 30 fps, seis animações simultâneas); qualquer falha de abertura, decodificação ou busca devolve a prévia estática com um único aviso, sem pânico e sem bloquear a interface.

**Requisito de build e execução:** na Arch, `pacman -S ffmpeg` instala os `libav*` e os cabeçalhos que o build usa (mais `pkg-config` e `libclang`, ambos em `base-devel`/pacotes padrão de build). O vínculo é dinâmico via pkg-config: em tempo de execução as bibliotecas do sistema precisam estar presentes — a mesma postura que o app já tem com GTK/GStreamer no Linux. Sem o recurso `webm-stickers` (`--no-default-features`), o módulo vira um stub: o app compila sem libav e as figurinhas webm ficam na prévia estática. Em builds com libav sem libvpx, stickers VP9 caem para o decodificador nativo e perdem o alfa (o fallback é automático; na Arch o `ffmpeg` traz libvpx).

**Medições** (release, uma thread de decodificação, máquina do spike — 14 núcleos, ffmpeg 9.1): sticker 512×512 com alfa decodifica a ~1,4 ms/quadro na resolução nativa e a ~1,1 ms/quadro já convertido para o tamanho de bolha (~220 px); clip 240p com alfa fica em ~0,8 ms/quadro nativo. Reproduza com `cargo test --release bench_decode -- --ignored --nocapture` dentro de `experimental/egui-chat`.

Para depurar desempenho, `RUSTGRAM_STICKER_PERF=1` imprime por segundo o tempo médio de render e de upload por quadro, quadros por segundo, quantos vieram do cache e o intervalo médio entre frames da interface. `RUSTGRAM_STICKER_FIXTURE_TGS=/caminho/arquivo.tgs` anima os stickers das fixtures locais sem conexão; `RUSTGRAM_STICKER_FIXTURE_WEBM=/caminho/arquivo.webm` faz o mesmo para figurinhas de vídeo (com as duas variáveis, os ladrilhos da prévia alternam Lottie e webm):

```sh
RUSTGRAM_STICKER_FIXTURE_TGS="$PWD/fixtures/exemplo.tgs" cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --cache --fixture-sticker-history
```

![Figurinha animada no meio de um quadro, no histórico](screenshots/sticker-animation-bubble.png)

![Painel de stickers com as prévias animando](screenshots/sticker-animation-panel.png)

![Figurinha de vídeo webm animada no histórico](screenshots/webm-sticker-bubble.png)

![Figurinhas de vídeo webm animando no painel](screenshots/webm-sticker-panel.png)

## Sessão do Telegram

```sh
cargo run --release --locked --manifest-path experimental/egui-chat/Cargo.toml -- --live
```

Use o perfil do Rustgram e feche o cliente Slint antes de conectar. Se o perfil ainda não estiver autenticado, a tela de telefone reutiliza os países e a formatação do cliente nativo; **Next** valida localmente e só então pede um código ao núcleo. Este modo usa histórico e atualizações do Telegram, envia texto ou um arquivo arrastado à janela (até 64 MB), e oferece respostas, edição de texto simples, reações, encaminhamento, exclusão com confirmação e arquivamento. No Linux, um vídeo ou GIF visível de até 20 MB pode tocar sem som.

## Hot reload do tema

```sh
cargo run --release --locked --manifest-path experimental/egui-chat/Cargo.toml -- --live --dev
```

Com a janela aberta, salve as alterações em [theme.json](theme.json) para testar cores, tipografia, medidas da lista e do histórico, escala da interface, menu de fotos e ícones de Arquivados e Mensagens salvas. O mesmo parâmetro funciona com `--cache`. Use `RUSTGRAM_EGUI_THEME` para carregar outro arquivo de tema. Um arquivo inválido mantém o último tema válido e registra o erro no terminal. Os valores base e a calibração estão documentados em [DESIGN_SYSTEM.md](DESIGN_SYSTEM.md).

Alterações na lógica Rust continuam exigindo recompilação.

O layout tem três modos: em janelas menores que 640 pt, mostra a conversa selecionada (ou a lista quando nenhuma conversa está selecionada); a partir de 640 pt, mostra lista e histórico; Info aparece quando também cabe sua largura mínima atual. Ao reduzir a janela, Info é ocultada automaticamente e volta a aparecer quando há espaço, preservando a preferência e as larguras redimensionadas pelo eframe. `Ctrl+F` e o campo de busca da lista abrem a busca global, com as abas Chats e Messages. A lupa do cabeçalho mantém a busca na conversa. Com espaço suficiente, o avatar do cabeçalho ou `Ctrl+]` abre/fecha Informações.

Para conferir os três modos com conversas sintéticas, sem abrir perfil ou usar a rede:

```sh
cargo run --manifest-path experimental/egui-chat/Cargo.toml -- --fixture-responsive-columns
```

As variantes `--fixture-responsive-columns-small`, `--fixture-responsive-columns-medium` e `--fixture-responsive-columns-large` iniciam a mesma fixture em larguras predefinidas.

![Modos responsivos da lista, histórico e painel Info](screenshots/responsive-columns.png)
