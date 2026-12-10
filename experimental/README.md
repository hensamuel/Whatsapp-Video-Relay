# Backends experimentais — Go e Rust

Esta branch isola os protótipos da versão funcional em main. Os dois backends são objetivos independentes, não apenas otimizações do Node.js.

## Organização proposta

- experimental/go/: implementação nativa em Go; avaliar Whatsmeow como transporte multidispositivo.
- experimental/rust/: implementação nativa em Rust; avaliar bibliotecas de transporte e a manutenção necessária antes de assumir compatibilidade.
- experimental/benchmarks/: metodologia e resultados comparáveis.

Nenhum protótipo funcional está implementado neste momento.

## Critérios de paridade

1. Vinculação via QR e sessão persistente, com armazenamento de credenciais isolado.
2. Grupo explicitamente autorizado e envio inicialmente desativado.
3. Recebimento de mensagens novas, histórico e reconexão; verificar histórico a cada 60 segundos.
4. Detectar respostas manuais e duplicatas, preservar IDs e citar o link original sem inventar participantes.
5. Download via yt-dlp/Threads, remux ou conversão FFmpeg sob demanda.
6. Fila persistente, recuperação de falhas e estados de envio incerto; não repetir automaticamente envios incertos.
7. Painel HTTP local equivalente, em português brasileiro.
8. Testes de integração com transporte simulado e validação real em grupo de teste autorizado.

## Medição

Referência do Baileys: 158,1 MiB PSS em repouso, 0,03% CPU em 60 segundos. Medir cada implementação após sincronização, com mesma janela de histórico e fila vazia, usando PSS/USS/RSS, CPU, latência de detecção e picos durante download e envio. Registrar versão, hardware, duração e processos auxiliares. Medir também após execução prolongada.

As metas de RAM são exploratórias, não garantias. Não comparar um protótipo desconectado com o backend atual conectado. Evitar um wrapper em Go/Rust que mantenha Node.js ou Chromium residente como transporte, pois não testaria a alternativa nativa pretendida.

## Segurança e promoção

Usar diretórios de dados e sessões separados, grupo de teste e envio desativado por padrão. Nunca publicar QR, credenciais, bancos reais, cookies ou mensagens privadas. Não executar duas instâncias de envio no mesmo grupo. Bibliotecas não oficiais podem mudar ou causar restrições na conta.

Experimentos aprovados seguem para dev por integração seletiva e passam por testes de regressão antes de chegar a main. Não mesclar indiscriminadamente todos os protótipos.
