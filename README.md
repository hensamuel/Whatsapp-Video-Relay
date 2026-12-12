# WhatsApp Video Relay (WVR) — v0.2.1-dev

Aplicação local para Linux que baixa vídeos de links do Facebook, Instagram, Threads e TikTok e responde à mensagem original em um grupo autorizado do WhatsApp. Painel web em português brasileiro, fila persistente SQLite, proteção contra reenvios e dois backends de conexão.

## Instalação

No CachyOS/Arch Linux, clone o repositório em uma pasta permanente:

```bash
git clone https://github.com/hensamuel/Whatsapp-Video-Relay.git
cd Whatsapp-Video-Relay
./install.sh
./install-light.sh
./start.sh --baileys
```

O instalador principal prepara Node.js >=22.13, Python, yt-dlp, yt-dlp-threads e FFmpeg. O modo leve usa Baileys 7.1.1 e better-sqlite3, sem navegador em execução. Se a instalação bloquear scripts nativos, no npm que oferece essa interface use:

```bash
cd light
npm install-scripts approve baileys better-sqlite3 protobufjs
npm rebuild --foreground-scripts
cd ..
./install-light.sh
```

Em caso de falha de compilação nativa no Arch, instale base-devel. Em outras distribuições, instale as dependências equivalentes antes de rodar os scripts.

Abra http://127.0.0.1:8765. Vincule a conta pelo QR Code (WhatsApp > Aparelhos conectados). Selecione somente o grupo destinado aos vídeos, verifique o histórico, revise os itens pendentes e ative o envio. Nenhuma mensagem deve ser enviada sem grupo autorizado e citação original disponível.

## Backends

- Baileys: recomendado para menor consumo; conexão direta, histórico sincronizado localmente e autenticação em SQLite. A correção da v0.2.1-dev recupera o participante original em raw.participant quando raw.key.participant não estiver presente.
- Chromium: alternativa de compatibilidade via whatsapp-web.js. Execute ./start.sh --chromium. Instale Google Chrome ou Chromium; HVR_CHROME permite indicar o caminho do binário. O Chromium continua sendo o padrão quando nenhum argumento é informado, por compatibilidade com a instalação anterior.

A troca de backend pausa o envio automaticamente. Use a mesma conta, mas não execute duas instâncias simultâneas, nem compartilhe o diretório de dados entre instâncias. Cada backend tem sua própria sessão.

## Histórico, fila e envio

- Verificação a cada 60 segundos por padrão, configurável de 30 a 600 segundos. O painel permite escolher 50 a 2.000 mensagens por verificação (padrão 250).
- O modo leve mantém até 4.000 mensagens recentes do grupo autorizado (ou duas vezes a janela configurada, se maior). A sincronização remota é assíncrona e pode ser incompleta; a leitura periódica é da base local. Solicitações remotas adicionais são limitadas a 50 mensagens, com intervalo mínimo de cinco minutos, e não garantem retorno.
- Links históricos desconhecidos, atrasados ou com múltiplos links exigem revisão. Confira a conversa antes de aprovar ou repetir um envio incerto.
- O programa processa um vídeo por vez, verifica respostas próprias em vídeo com citação, confere o link original e registra o ID do envio. Mensagens alteradas ou removidas são invalidadas quando o evento é recebido. Não há garantia de histórico completo nem de eliminação de corridas entre respostas manuais e automáticas.
- A pausa impede novos envios, mas um envio em andamento pode terminar. Não responda manualmente enquanto a automação está enviando.

## Download e conversão

yt-dlp e yt-dlp-threads baixam as mídias suportadas. FFmpeg utiliza remux sem recodificação quando H.264/AAC, formato, dimensões e tamanho são compatíveis; caso contrário, converte para MP4/H.264/AAC. Limite padrão de 15 MiB, configurável de 5 a 50 MiB; até quatro threads de vídeo por padrão (HVR_FFMPEG_THREADS). Playlists, álbuns com múltiplos vídeos e transmissões ao vivo não são suportados. Cookies do Firefox são opcionais e usados apenas quando o download público falha, se habilitados. Use somente mídias que tem autorização para baixar e compartilhar.

Para atualizar os extratores, pare o serviço:

```bash
.venv/bin/python -m pip install -U yt-dlp yt-dlp-threads
```

## Serviço em segundo plano

Pare a instância manual antes de instalar o serviço:

```bash
./service.sh install --baileys
systemctl --user status hs-video-relay
journalctl --user -u hs-video-relay -f
```

O serviço inicia no login. Para removê-lo: ./service.sh remove. Para interromper: systemctl --user stop hs-video-relay.

## Atualização do antigo HS Video Relay

O nome público mudou para WhatsApp Video Relay (WVR). Foram mantidos deliberadamente o diretório de dados legado ~/.local/share/hs-video-relay (ou $XDG_DATA_HOME/hs-video-relay), o nome do serviço systemd e as variáveis HVR_* para compatibilidade. Isso permite continuar usando as sessões e o histórico sem migração obrigatória.

Antes de atualizar, pare o WVR e faça backup privado dos dados. Não copie bancos SQLite, sessões, cookies, node_modules, .venv ou arquivos temporários para o Git. Não restaure um backup antigo depois de novos envios sem conferir o WhatsApp.

O painel escuta apenas em 127.0.0.1 e mudanças exigem origem local e token de sessão; não o exponha na rede. As bibliotecas de WhatsApp são não oficiais, sujeitas a mudanças e restrições da conta. Não há garantias de funcionamento futuro. O projeto não contorna bloqueios do WhatsApp.

## Desempenho e testes

Referência medida no PC de desenvolvimento, em repouso: aproximadamente 1.181 MiB PSS com Chromium e 158,1 MiB com Baileys (redução de 86,6%). O modo leve apresentou média de 0,03% de CPU em 60 segundos. As medidas dependem do hardware e da sessão.

```bash
npm run check
npm test
```

11 testes locais cobrem plataformas, fila e persistência, IDs de mensagens, respostas manuais, grupos, conversão/remux FFmpeg e adaptador Baileys com socket simulado. Autenticação e envio real foram validados no PC do autor com a correção de participante. A estabilidade prolongada e a cobertura de histórico remoto ainda exigem validação.

## Desenvolvimento

- main: versão funcional de referência; recebe somente mudanças validadas.
- dev: desenvolvimento regular e correções candidatas à main.
- experimental: pesquisas e protótipos isolados, inclusive backends nativos em Go e Rust, sem substituir o backend atual antes da validação.

Fluxo: experimental -> dev -> main para experimentos aprovados; dev -> main para melhorias regulares. Sessões reais nunca devem fazer parte do repositório.

Referências: [Baileys](https://github.com/WhiskeySockets/Baileys), [whatsapp-web.js](https://docs.wwebjs.dev/), [yt-dlp](https://github.com/yt-dlp/yt-dlp), [yt-dlp-threads](https://pypi.org/project/yt-dlp-threads/).

### Rust v0.6.0-dev — caixa de entrada durável

O grupo selecionado possui `jobs/<hash>/inbox.sqlite`, com mensagens protobuf, remetente, horário e índices de respostas/alterações. A captura de mensagens e de histórico ocorre antes da confirmação pela biblioteca. Conversas fora do grupo não são arquivadas. A reconciliação local roda a cada 60 s, prioriza respostas e alterações, preserva registros legados e valida o cache antes do envio. Mensagens antigas/offline continuam em revisão, sem disparo retroativo. A consulta ao celular usa até 50 mensagens e a referência mais antiga das últimas 50 disponíveis, com fallback para a referência legada. O retorno do celular ainda depende do WhatsApp. O ledger de trabalhos permanece compatível com versões anteriores; não há sincronização inversa com Baileys. A mídia tenta remux antes de recodificar. Testes reais de pareamento, histórico, citação e consumo são necessários antes de promover a branch.

A busca ampla de 7 dias é opcional, exige envio pausado e depende do suporte do celular; a resposta ao pedido não garante que todas as mensagens chegaram. Para permitir fallback com cookies do Firefox, inicie com `WVR_COOKIES_FIREFOX=1` (opcional, desabilitado por padrão). O cache mantém até 4.000 mensagens comuns, além de links e respostas relevantes. O painel mostra total e pendentes de reconciliação.
