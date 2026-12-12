# Protótipos nativos WVR — 0.1 experimental

Dois executáveis independentes: Go (Whatsmeow, commit c9d56b97bb4c442a549805dc8421e097ad3f72f5) e Rust (whatsapp-rust, commit e5e92199132ae6bc8302df253c75402f56c9a370). Não executam Node.js nem Chromium. O shell compartilhado chama yt-dlp, FFprobe e FFmpeg apenas durante um trabalho.

## Compilar no Linux

No CachyOS, instale as ferramentas necessárias (Go >= 1.26; Rust >= 1.95; GCC, pkg-config, FFmpeg e yt-dlp). O Rust usa SQLite incluído no backend. O Go usa CGO. Se preferir, instale yt-dlp e yt-dlp-threads em um venv conforme a documentação principal. Os launchers detectam .venv/bin/yt-dlp; WVR_YTDLP aceita um caminho absoluto alternativo.

```sh
sudo pacman -S --needed go rust base-devel pkgconf ffmpeg yt-dlp
git switch experimental
git pull --ff-only
cd experimental/go
go mod tidy
go test ./...
go build -trimpath -ldflags="-s -w" -o wvr-go .
cd ../rust
cargo test
cargo build --release
cd ../..
```

As dependências diretas de transporte estão fixadas nos commits indicados acima. Os arquivos go.sum e Cargo.lock serão gerados ao resolver dependências pela primeira vez; ainda não estão versionados. O workflow CI verifica compilações e testes sem autenticar no WhatsApp. 

## Vincular e observar (sem enviar)

Pare o HVR anterior e use somente um protótipo de cada vez. Execute da raiz:

```sh
./experimental/run-go.sh
# OU
./experimental/run-rust.sh
```

Escaneie o QR no celular (Aparelhos conectados). Quando uma mensagem chegar em grupo, o terminal mostra o JID daquele grupo. Não compartilhe o QR nem os identificadores privados. Pare o programa com Ctrl+C.

Cada backend tem sua própria sessão SQLite: ~/.config/wvr-native-go e ~/.config/wvr-native-rust (ou XDG_CONFIG_HOME). Nunca aponte WVR_NATIVE_DATA para o diretório do HVR antigo ou para o mesmo diretório de outro backend. O launcher aplica umask 077. Não publique bancos de sessão.

## Teste real de envio

Crie um grupo de teste e use o JID identificado acima. Não use simultaneamente outro relay nesse grupo. No Fish ou Bash:

```sh
env WVR_GROUP='JID_DO_GRUPO@g.us' WVR_SEND=1 ./experimental/run-go.sh
# OU
env WVR_GROUP='JID_DO_GRUPO@g.us' WVR_SEND=1 ./experimental/run-rust.sh
```

Envie um link novo do Facebook, Instagram, Threads ou TikTok de outra conta, depois da conexão. A fila é processada a cada 60 segundos. Confira no WhatsApp se a resposta é um vídeo MP4 e cita o link original. Não use o grupo de produção enquanto os protótipos não forem validados.

O envio fica desativado sem WVR_SEND=1; sem WVR_GROUP o programa apenas observa JIDs. O processamento exige grupo autorizado, mensagem recebida de outra conta, timestamp posterior à conexão e exatamente um link suportado. Um grupo de teste separado é essencial: as bases de deduplicação não são compartilhadas entre implementações.

## Escopo e limitações

- Sessão SQLite, QR, recepção de mensagens, fila limitada a 32 itens, download/conversão, upload e citação de mensagem original implementados no código.
- Registro persistente de estados por ID (hash SHA-256) em arquivos privados, com reserva exclusiva e transições. Não é ainda a fila SQLite do WVR principal. Uma mensagem já reservada nunca é reenviada automaticamente; itens interrompidos, pendentes após reinício, incertos e excedentes exigem intervenção manual (não há UI de recuperação nesta etapa).
- O ciclo de 60 segundos lê a fila local, não busca o histórico remoto. Eventos de histórico remoto, reconciliação integral, edição/exclusão em todos os formatos, respostas manuais fora da sessão ativa e paridade com o painel ainda não foram validados. Não há garantia de evitar uma resposta concorrente enviada manualmente.
- Só mensagens de texto/link simples; não implementa todos os wrappers, legendas, cookies, remux sem recodificação ou todos os formatos do WVR principal. Conversão H.264/AAC com limite de 15 MiB; processos auxiliares sob demanda.
- Protótipos em terminal, sem painel web nesta etapa. O código tem testes de domínio e de deduplicação. Compilação em CI e teste real são requisitos antes de qualquer promoção; nenhum teste real foi executado pelo autor do código neste ambiente.
- APIs não oficiais sujeitas a mudanças; não há garantia de disponibilidade ou de ausência de restrições na conta.

## Benchmark

Use a mesma máquina, uma sessão já sincronizada, fila vazia e nenhuma mídia em processamento. Teste uma implementação por vez durante pelo menos 5 minutos. Compare PSS, USS, RSS e CPU do binário residente com o Baileys (158,1 MiB PSS e 0,03% CPU em repouso). Capture também picos do executável e dos subprocessos durante o processamento. 

```sh
smem -P 'wvr-go|wvr-rust' -t -k
pidstat -p (pgrep -x wvr-go) 5 60
# Fish: substitua wvr-go por wvr-rust no teste Rust.
```

Desconsidere o smem da soma. Não compare um cliente desconectado com um conectado.

A promoção experimental -> dev -> main permanece seletiva e depende de testes reais de paridade.

## Painel Rust 0.2.0
A interface reaproveita o CSS original e é servida pelo próprio binário em http://127.0.0.1:8765 (WVR_PANEL_PORT permite outra porta). Pare o backend Node antes de iniciar. Mostra conexão, QR temporário, grupo configurado, modo de envio e estados locais. Somente leitura: seleção de grupo, envio e configuração continuam pelo terminal; não há busca de histórico, reenvio ou recuperação de fila. O painel não expõe links nem IDs completos. A atualização ocorre a cada cinco segundos somente com a página visível. Não há servidor Node nem dependências HTTP adicionais. O painel é local, não deve ser publicado por proxy. A compilação e o consumo desta revisão precisam ser validados.

## Rust 0.3.0-dev — controles locais
Lista grupos por solicitação (sem participantes), seleciona grupo e salva nome/JID em settings.json na pasta de dados Rust. O envio pelo painel é pausado a cada reinício; WVR_SEND=1 continua sendo uma autorização explícita do terminal. Para ativar pelo painel, liste os grupos e confirme o selecionado. O ciclo continua em 60 s, somente mensagens novas após conexão e habilitação; pausa/troca de grupo invalida a autorização dos trabalhos em memória, um envio já iniciado pode terminar. Links e erros ficam em arquivos auxiliares locais; registros antigos são preservados. Não há reprodução de histórico nem recuperação/reenvio automático após reinício. O painel usa HTTP loopback, valida Host, Origin e cabeçalho de ação para POST, sem CORS. Não exponha a rede. Teste em grupo separado.

## Rust 0.4.0-dev — histórico conservador
Pare o backend JavaScript antes da migração. O botão Verificar histórico importa somente o grupo selecionado do banco original (HVR_DATA/relay.sqlite ou ~/.local/share/hs-video-relay/relay.sqlite, respeitando XDG_DATA_HOME), aberto em modo somente leitura. IDs serializados são normalizados para o ID WhatsApp; enviados, respostas e estados incertos bloqueiam duplicação, e pendências antigas entram em revisão. Também verifica o cache Baileys e recebe eventos HistorySync do WhatsApp para o grupo selecionado; não solicita histórico remoto sob demanda nem garante que todo o passado tenha sido entregue. Repetir a importação não reenvia nada. Registros interrompidos em fila/download viram revisão, e envio interrompido vira incerto. Ativação sempre exige a verificação pelo painel a cada execução/seleção; WVR_SEND=1 não ignora a barreira. Se não houver banco anterior, o painel informa a ausência; nenhuma mensagem antiga é enviada. Histórico incompleto não é prova de que um vídeo não foi enviado. Testes de importação e recuperação incluídos.

## Rust 0.4.1-dev
Com o envio pausado, selecione o grupo e envie uma mensagem de texto nova pelo celular vinculado. O painel usa a mensagem observada como referência para solicitar até 100 mensagens anteriores ao celular (PDO fetch_message_history_with_id). Clique em Buscar no celular. O pedido é assíncrono; não garante que o celular responda ou entregue tudo. O painel distingue pedido enviado, resposta correlacionada e ausência de resposta após dois minutos. Mensagens antigas e links recebidos com envio pausado ficam em revisão, não são enviados automaticamente. A lista prioriza revisão e falhas. Nenhum novo processo residente.

## Rust 0.4.2-dev
Diagnóstico de histórico: registro explícito de referência, chegada do POST, pedido PDO, retorno de blocos e correlação. Execute `env WVR_HISTORY_DEBUG=1 ./experimental/run-rust.sh` para habilitar metadados de logs internos da biblioteca (sem texto de mensagens, identificadores ou conteúdo bruto). O painel mostra blocos sem correlação e erros de transporte. Nenhuma mudança na política de reenvio.

## Rust 0.4.3-dev
Experimento de compatibilidade PDO: envia timestamp em segundos por padrão, em vez de milissegundos, sem mudar quantidade, referência ou política de envio. `WVR_HISTORY_TIMESTAMP=ms` restaura o comportamento anterior. O log informa a unidade. Hipótese de compatibilidade baseada no relato Baileys #2853; a biblioteca Rust já testa o atributo privacy_sensitive para HistorySyncOnDemand. Não garante retorno do celular. Mantenha o envio de vídeos pausado durante os testes.

## Rust 0.5.0-dev — consolidação
Referências de histórico persistentes por grupo, importadas também do cache Baileys (timestamp normalizado da coluna ts). Não é necessário enviar uma nova mensagem a cada reinício se houver referência válida. O PDO continua experimental e não garante retorno. O painel não descarta conexões por saturação silenciosamente, registra falhas HTTP e desabilita controles quando a atualização falha. A fila aceita aprovação individual de revisão/falha apenas quando há texto original e participante válidos, grupo ativo e confirmação do usuário. Nunca aprova automaticamente envios incertos, enviados, manuais ou invalidados. A citação é reconstruída a partir do texto original; mensagens sem dados suficientes não são elegíveis. A fila continua limitada a 32 e o ciclo de 60 s é preservado. O launcher verifica dependências de mídia. Pare o Baileys antes de testar; não há sincronização inversa Rust → Baileys, portanto confira envios Rust antes de voltar ao backend anterior. Nenhuma promoção a main/dev nesta etapa.

Ações Já respondido e Ignorar encerram individualmente itens em revisão, falha ou envio incerto, sem enviar vídeo. Testes cobrem aprovação, rejeição de repetição e citação recuperada do cache.

## Rust 0.5.1-dev — recuperação offline
Mensagens do grupo entregues antes de Connected ou marcadas como offline são persistidas para revisão, sem envio automático. Eventos de início, fim e interrupção da fila offline são registrados sem conteúdo. A busca PDO automática roda enquanto o envio está pausado, a cada ciclo de 60 s após espera inicial de 15 s, respeitando cooldown e evitando repetir uma consulta bem-sucedida para a mesma referência; sem resposta, tenta novamente após cinco minutos. A referência pode ser atualizada por mensagens offline e sincronizadas. O histórico preserva o timestamp original e aceita participante no envelope ou na chave. Respostas de vídeo encapsuladas também são reconhecidas e podem recuperar o link citado sem a mensagem original. A cobertura remota ainda depende do celular; mensagens já consumidas por versões anteriores podem não ser redeliveradas. Nenhum envio antigo é aprovado automaticamente.
