# Criar um tema para o Rustgram

Este guia cobre os temas do cliente egui em `experimental/egui-chat`. O V1 e o Visual V2 usam os mesmos tokens de cores; cada layout escolhe seus próprios valores padrão e medidas.

## Início rápido

1. Copie `experimental/egui-chat/theme.json` para um arquivo seu.
2. Edite o JSON sem remover as seções que quer preservar.
3. Inicie a versão de desenvolvimento egui. Para usar outro arquivo, defina `RUSTGRAM_EGUI_THEME` antes de iniciar.
4. Abra **Rustgram → Aparência** e alterne entre V1 e Visual V2. O arquivo é relido enquanto o app está aberto.

Exemplo mínimo funcional:

```json
{
  "colors": {
    "windowBg": "#121212",
    "windowFg": "#eeeeee",
    "historyBg": "#181818",
    "historyTextOutFg": "#eeeeee",
    "dialogsTextFg": "#bdbdbd",
    "windowActiveTextFg": "#e68e0d",
    "activeButtonBg": "#e68e0d",
    "activeButtonFg": "#121212"
  }
}
```

O parser aceita um objeto JSON `Theme` com as seções `colors`, `metrics`, `typography`, `tooltip`, `photoMenu` e `sidebarIcons`. Todas são opcionais: chaves ausentes recebem os padrões do tema clássico. Chaves desconhecidas são rejeitadas. As cores usam strings hexadecimais `#RRGGBB` ou `#RRGGBBAA`; arrays de cores, como `peerNameFg`, devem conter exatamente a quantidade definida no tipo. Métricas e tamanhos de tipografia são números positivos finitos. Consulte `theme.json` versionado para todas as chaves, os nomes camelCase exatos e os tipos suportados.

## Tema padrão

A paleta padrão (V1 e V2, claro e escuro) segue o ícone do app. **Azul é ação**: links, botões, seleção e mensagens enviadas. **Laranja é sinal**: contadores e menções não lidas, separador de não lidas e linha da aba ou campo ativo. Vermelho continua reservado a erro e exclusão. O gradiente azul → malva → laranja aparece só no papel de parede padrão do V2 e no avatar de Mensagens salvas; superfícies de leitura usam cor sólida. O teste `brand_themes_keep_text_readable_without_high_contrast` fixa os contrastes mínimos nos quatro temas.

## Local e ativação

Em desenvolvimento, o caminho padrão é `experimental/egui-chat/theme.json`, resolvido a partir de `CARGO_MANIFEST_DIR`. `RUSTGRAM_EGUI_THEME` substitui esse caminho por um arquivo escolhido por você. A versão de pacote não inicia o watcher de `theme.json`; use o caminho de desenvolvimento para experimentar overrides JSON. O arquivo padrão versionado também serve de catálogo completo dos campos.

No app, o tema fica em dois lugares. **Configurações → Configurações de conversa** tem o cartão **Rustgram** (o tema nativo, ativo por padrão, que mantém a escolha claro/escuro/sistema), **Telegram claro**, **Telegram escuro** e os temas oficiais do catálogo da conta, reconhecidos pelo campo `emoticon`. **Rustgram → Temas** tem **Rustgram escuro** (o padrão), **claro** e **sistema**, **Omarchy** (quando detectado), os temas personalizados da conta, **Alto contraste** e o tema **Só nesta conversa**, que vale apenas neste dispositivo. Passar o mouse em um cartão mostra uma prévia sem aplicar. As escolhas são exclusivas: selecionar um tema substitui o anterior. As preferências são persistidas. Um tema personalizado que só tem o arquivo `.tdesktop-theme`, sem `ThemeSettings`, não é listado. As paletas do Telegram ficam em `src/telegram_palettes.rs`.

No Linux, o Rustgram acompanha `$XDG_STATE_HOME/omarchy/current/theme/colors.toml`, usando `~/.local/state/omarchy/current/theme/colors.toml` quando `XDG_STATE_HOME` não está definido. Também tenta `~/.config/omarchy/current/theme/colors.toml` como compatibilidade. A integração observa mudanças em `colors.toml`, `theme.generation` e trocas atômicas do tema, agrupando eventos e atualizando a janela aberta. Não escreve nos arquivos Omarchy. Um arquivo ausente ou inválido mantém a última paleta válida.

Precedência visual: **Omarchy > tema Telegram local escolhido para a conversa > escolha claro/escuro local da conversa > tema Telegram local do perfil > tema nativo do sistema > `theme.json` de desenvolvimento > modo manual**. Omarchy aplica a paleta externa ao V1/V2 e suspende `theme.json`; escolher outro tema restaura a escolha da conversa ou a fonte seguinte. O eframe fornece o tema do sistema quando o backend nativo conhece a preferência; mudanças disponíveis atualizam a janela e fontes que não expõem preferência usam o modo manual. Alto contraste é aplicado por cima da fonte selecionada.

Os catálogos da conta e de conversa são carregados ao abrir uma das telas de tema. Uma atualização `updateTheme` recebida pelo fluxo de updates do Telegram notifica a janela egui para buscar o catálogo de novo; não há polling periódico. Rajadas são agrupadas em uma consulta em voo e uma consulta final, e respostas de uma sessão anterior são descartadas. Cada entrada local do perfil/conversa usa as variantes `ThemeSettings` recebidas do Telegram: dia/noite, accent, outbox accent e cores de mensagens. Os tokens de texto derivados passam pela verificação de contraste; dados sem variante/cor disponível usam a paleta-base V1/V2. Ao atualizar o catálogo, a escolha local existente é reaplicada; Omarchy continua tendo precedência. Os temas da conta e os de **Só nesta conversa** são aplicados localmente e não escrevem no Telegram. Em uma conversa privada, **Tema desta conversa**, em Configurações, chama `messages.setChatTheme` e muda o tema para as duas pessoas; **Sem tema** o remove.

## Contraste e legibilidade

Teste texto normal, texto secundário, links, estados selecionados e ícones contra cada superfície que usam. Prefira contraste de pelo menos 4,5:1 para texto normal e 3:1 para texto grande e elementos gráficos. Não use apenas cor para comunicar erro, seleção ou estado online. A integração Omarchy ajusta cores de texto incompatíveis; **Alto contraste** eleva os principais tokens de texto para 7:1 e links para 4,5:1. Transparência e fundos de imagem ainda precisam de revisão visual.

## Recarregar, restaurar e diagnosticar

Salve o JSON no disco: no modo de desenvolvimento o watcher verifica alterações em intervalos curtos e aplica o próximo arquivo válido sem reiniciar. Um JSON inválido mantém o tema anterior e imprime o motivo no terminal. Confira vírgulas, aspas, nomes camelCase, valores hexadecimais e números positivos; chaves desconhecidas também invalidam o arquivo.

Para restaurar o tema JSON padrão, remova `RUSTGRAM_EGUI_THEME` e reverta as edições locais de `experimental/egui-chat/theme.json`, ou copie novamente o arquivo versionado. Para deixar de acompanhar Omarchy, escolha **Rustgram** em **Rustgram → Temas**. Sem uma instalação Omarchy detectável, a opção não aparece.

## Limites atuais

O tema nativo é usado quando a plataforma de eframe publica a preferência; isso varia por backend e sistema operacional. O catálogo Telegram depende das respostas `account.getThemes` e `account.getChatThemes`, e não baixa documentos ou wallpapers dos temas. No Visual V2, linhas da gaveta e controles principais usam foco egui, exibem o foco visível e podem ser percorridos por Tab/Shift+Tab; Enter ativa botões focados. Escape fecha a gaveta e restaura o foco ao botão Menu que a abriu. A cobertura de teclado é executada com eventos egui simulados nos testes offline; a auditoria completa de todas as ações pintadas do compositor e dos demais modais ainda pode revelar lacunas.
