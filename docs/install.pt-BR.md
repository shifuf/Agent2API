# Instalação e implantação

Esta página é o **guia completo de instalação e operação** das três formas de entrega: **desktop** (Windows / macOS / Linux), **servidor** (Windows / Linux, sem interface gráfica) e **Docker**. Se não souber qual escolher, comece pela tabela abaixo.

Depois de instalar, qualquer forma é gerenciada pelo **painel no navegador** (contas, chaves de gateway, relatórios) — o painel usa a mesma porta do gateway; a forma desktop tem também a janela do aplicativo.

[简体中文](./install.md) | [English](./install.en.md) | [繁體中文](./install.zh-Hant.md) | [日本語](./install.ja.md) | [한국어](./install.ko.md) | **Português (BR)**

## Configuração de canais e modelos (este fork)

O gerenciamento de modelos mantém o catálogo upstream e permite consultar, buscar, selecionar e testar modelos por provedor. Grupos de roteamento continuam gerenciando IDs públicos, associações upstream e estratégias, com suporte a chat, geração/edição de imagens e grupos de um membro. Buscar ou ativar um modelo upstream não cria um ID público.

Contas e grupos de provedores também permitem buscar modelos upstream. Canais personalizados selecionam modelos permitidos por grupo de Key. Nas configurações da conta, abra Credenciais e escolha Ver detalhes das credenciais para consultar, copiar ou ocultar os valores salvos, sem preencher o campo de substituição. A tela móvel da conta oferece a mesma opção. É necessária uma sessão de administrador ou a Key de administração do ambiente; Keys comuns do gateway não podem consultar esses dados. Ocultar, sair da visualização ou fechar limpa os valores exibidos.

1. Em Contas, clique em Adicionar canal personalizado (também disponível em Adicionar conta → Modelo de API), escolha um provedor ou modelo de API e informe a URL da API e os grupos de Key nomeados. Cada grupo aceita várias chaves, com Keys e Modelos compatíveis gerenciados em seções separadas. Você pode salvar um canal sem selecionar modelos e configurá-los depois. Busque modelos por grupo ou use Buscar modelos de todos os grupos; depois selecione os modelos e confirme. Buscar a lista não seleciona modelos automaticamente; grupos sem modelos selecionados ou desativados não encaminham solicitações.
2. Em Roteamento → Criar grupo, informe o nome e o ID público, escolha Chat ou Imagem e selecione os modelos upstream obtidos por provedor e as contas participantes. Use um membro para um modelo ou vários para múltiplos canais. O ID público pode ser igual ao ID upstream; apenas grupos salvos reservam nomes. Membros e grupos aninhados devem ter o mesmo tipo.
3. Crie, edite ou visualize uma Key do gateway separadamente e use Escopo permitido na lista para selecionar canais e modelos públicos de forma independente. Os painéis de seleção oferecem busca, prévia da seleção e confirmação. As duas restrições se aplicam juntas. Sem canais selecionados, todos são permitidos; sem modelos selecionados, todos os modelos publicados são permitidos. Excluir um canal preserva as restrições existentes das Keys.
4. Gerencie assinaturas e instale ou importe o núcleo na página Proxies. Os nós podem ser usados por contas e pools de proxies. Parar o núcleo ou desativar um nó não faz as solicitações vinculadas usarem uma conexão direta.

Os canais usam formulário central, com painéis laterais para editar Keys e selecionar modelos. As opções exigem contas ativas com credenciais e permissão para o modelo. Clientes e Keys do gateway mostram apenas grupos ativos com upstreams disponíveis. Restrições antigas indisponíveis são preservadas sem ampliar permissões.

### Migração de rotas na atualização

Antes de atualizar, pare o contêiner e copie todo o diretório de dados, incluindo o banco e a chave de criptografia das contas. A primeira inicialização converte modelos e rotas individuais em grupos de forma atômica, preservando maiúsculas e minúsculas dos IDs públicos, estado, contas e estratégias. Rotas sem modelo publicado tornam-se rascunhos desativados. A configuração original fica no campo `routingGroupsMigrationV1` do banco; contas e Keys do gateway permanecem iguais. Reiniciar não repete a migração. Dados inválidos ou nomes em conflito interrompem a migração com erro explícito, sem sobrescrever a configuração original. Para voltar ao programa anterior, restaure o backup completo feito antes da atualização.

A página de roteamento identifica desenvolvedores e sugere grupos do mesmo modelo em canais diferentes. As sugestões não são publicadas por padrão. Ative os grupos automáticos explicitamente ou salve e ative um grupo personalizado. É possível ocultar, restaurar, copiar, ordenar, importar e exportar grupos. Cópias e importações começam desativadas. A exportação omite IDs de contas e regras com condições de diretórios locais; confira os canais e o escopo de contas antes de ativar uma importação.

As estratégias incluem ordem, rotação, inteligente, menor uso, ritmo de consumo, gratuito, velocidade, peso, manual e prioridade por provedor. Os membros podem usar contas selecionadas ou todas as contas de um canal, grupos aninhados e padrões de modelos. As regras aceitam contagem de tokens, imagens, esforço de raciocínio, cliente, intenção, compactação, fuso horário e diretórios. Intenção e esforço automático exigem um classificador e uma chamada adicional ao upstream; timeout ou resultado inválido retorna ao roteamento normal.

A prévia recebe condições da requisição e mostra regras correspondentes, preferências e motivos de exclusão sem enviar chamadas ou avançar a rotação. O timeout do primeiro conteúdo só troca de upstream antes de emitir conteúdo; a afinidade estrita nunca troca de conta. Novos grupos podem configurar um orçamento de espera para erros temporários, preservando o comportamento dos grupos antigos. No celular, abra Mais → Roteamento. Grupos desativados ou sem contas elegíveis não aparecem nas listas de modelos do cliente e das Keys. As restrições de modelos e canais da Key sempre se aplicam.

A estratégia de ordem tenta o primeiro membro disponível e só avança após uma falha que permite fallback; ela não distribui solicitações sucessivas entre todos os membros. Se o upstream retornar HTTP 200 sem conteúdo útil, configure o tempo limite do primeiro conteúdo (por exemplo, 20 segundos). Zero desativa esse limite e pode manter a espera até o cliente desconectar. A espera por falhas temporárias em 0 significa um orçamento de 60 segundos para novas tentativas após a falha, não um limite de primeiro conteúdo por membro. Desative a afinidade de sessão para começar sempre pelo primeiro membro; use rotação para alternar membros entre solicitações. O upstream não muda depois que o conteúdo começa a ser enviado.

## Sumário

- [Qual forma escolher](#qual-forma-escolher)
- [Desktop (Windows / macOS / Linux)](#desktop-windows--macos--linux)
- [Servidor (Windows / Linux, sem interface)](#servidor-windows--linux-sem-interface)
- [Docker](#docker)
- [Verificação e conexão do cliente](#verificação-e-conexão-do-cliente)
- [Acesso pela rede](#acesso-pela-rede)
- [Celular](#celular)

## Qual forma escolher

Escolha a linha que corresponde à sua máquina:

| Forma | Artefato | Interface | Observações |
| --- | --- | --- | --- |
| **Desktop Windows** (recomendado) | `Agent2API_<versão>_x64-setup.exe` | Janela do app | Instalador NSIS, instala em `C:\Program Files\Agent2API` por padrão e exige aprovação de administrador |
| **Desktop macOS** | `Agent2API_<versão>_universal.dmg` | Janela do app | Binário universal (Apple Silicon e Intel compilados separadamente e mesclados); macOS 10.15+ |
| **Desktop Linux** | `Agent2API_<versão>_amd64.deb` ou `Agent2API_<versão>_amd64.AppImage` | Janela do app | O deb instala no sistema (requer webkit2gtk-4.1 / gtk3); o AppImage é um único arquivo autossuficiente que roda em qualquer distribuição |
| **Servidor Windows** (sem GUI) | `agent2api-server-windows-amd64.zip` | **Painel no navegador** | Instalação por linha de comando, registrado como serviço do Windows — veja [Servidor](#servidor-windows--linux-sem-interface) |
| **Servidor Linux** (sem GUI) | `agent2api-server-linux-<arch>.tar.gz` | **Painel no navegador** | Instalação por linha de comando, sob systemd; o mesmo pacote também é o payload da atualização dentro do contêiner |
| **Docker** | `ghcr.io/shifuf/agent2api:latest` | **Painel no navegador** | Imagens amd64 / arm64, veja [Implantação com Docker](#docker) |

> Qual escolher: **você tem um desktop** (quer bandeja, iniciar com o sistema, importar o estado de login local) → app de desktop;
> **o servidor não tem interface gráfica** (Windows Server / servidor Linux) → o pacote de servidor;
> **já usa Docker** → a imagem.
>
> A forma desktop exige uma sessão gráfica e **não pode ser instalada em servidor sem interface**.
> O pacote de servidor não linka WebView / GTK: um executável e um diretório `ui/` bastam.

## Desktop (Windows / macOS / Linux)

Os **apps de desktop** (Windows / macOS / Linux) bastam ser iniciados após a instalação — **não é necessário instalar Node nem qualquer outro runtime**; o gateway roda dentro do processo do aplicativo e permanece na bandeja.

1. Na primeira execução, o gateway local (porta 3065) sobe dentro do processo do aplicativo e a janela principal abre. Se um diretório ou arquivo de dados de uma versão antiga for encontrado, um diálogo orienta a migração — basta seguir as instruções.
2. Clique em "Adicionar conta" na página de Contas, escolha um provedor e siga o diálogo: entre ou preencha as credenciais (login pela web / código por SMS / colar credenciais / importar o estado de login desta máquina).
3. Aponte o `base_url` do seu cliente OpenAI para `http://127.0.0.1:3065/v1` e preencha o `api_key` com qualquer coisa (por exemplo `sk-local`; o servidor não valida enquanto a autenticação estiver desativada).

Fechar a janela apenas minimiza para a bandeja, e o gateway continua encaminhando em segundo plano; para sair de verdade, clique com o botão direito no ícone da bandeja e escolha "Sair".

> **Primeira abertura no macOS**: o app dentro do dmg não tem assinatura de código nem notarização da Apple (assinar exige uma conta paga de Apple Developer — veja a explicação em `.github/workflows/build.yml`), então o Gatekeeper bloqueia a primeira execução. Libere uma vez em "Ajustes do Sistema → Privacidade e Segurança" e ele abre normalmente depois.
>
> **Notas do desktop Linux**: a bandeja depende de `libayatana-appindicator3` (a maioria dos ambientes traz; instale `libayatana-appindicator3-1` e reabra se o ícone não aparecer). Um AppImage precisa do bit de execução antes da primeira execução (`chmod +x`; o app o define automaticamente ao escolher "Abrir instalador"). Atualizações: o deb passa pelo instalador do sistema (ele pede sua senha uma vez), enquanto o AppImage é atualizado substituindo o arquivo.
>
> **Diferenças do desktop**: o "importar o estado de login desta máquina" do AutoClaw e do ChatGLM (智谱清言) só existe no Windows (ele lê texto cifrado do DPAPI, então essa seção fica oculta no macOS / Linux); os demais (Raccoon / CatPaw / Cline) leem arquivos em texto puro sob `HOME` e funcionam nas três plataformas. Bandeja, início automático, acesso pela rede e hospedagem do painel web também funcionam no macOS / Linux.

## Servidor (Windows / Linux, sem interface)

Para **servidores sem interface gráfica** (Windows Server, servidores Linux, instâncias na nuvem). Os artefatos são o mesmo binário `agent2api-server`: sem janela, sem bandeja, sem link com WebView / GTK e sem Node ou qualquer outro runtime em execução. O comando apenas **instala**; a partir daí tudo (contas, chaves, relatórios) acontece no painel no navegador.

O serviço roda como serviço do sistema: inicia no boot, reinicia sozinho após um travamento e não deixa console em segundo plano.

### Windows Server

Baixe `agent2api-server-windows-amd64.zip`, extraia e abra o PowerShell **como administrador**:

```powershell
Expand-Archive agent2api-server-windows-amd64.zip -DestinationPath C:\agent2api-pkg
cd C:\agent2api-pkg
.\install-service.ps1
```

O script instala o programa em `C:\Agent2API`, coloca os dados em `C:\ProgramData\Agent2API`, registra o serviço do Windows chamado `Agent2API` (`LocalSystem`, inicia no boot), adiciona uma regra de entrada no firewall e o inicia.

```powershell
# Local e porta personalizados
.\install-service.ps1 -InstallDir D:\apps\agent2api -DataDir D:\data\agent2api -Port 8080

# Administração do dia a dia
Get-Service Agent2API
Restart-Service Agent2API
Stop-Service Agent2API

# Desinstalar (mantém os dados); com -Purge apaga programa e dados juntos
.\install-service.ps1 -Uninstall
```

**Atualização com um clique**: instalações padrão como serviço Windows oferecem essa opção em Configurações → Atualizações. Após confirmar, o pacote Windows x64 é baixado e validado independentemente pelo hash oficial. Um processo temporário para o serviço, aguarda a liberação dos arquivos, faz backup, substitui e reinicia. A página é recarregada após confirmar a nova versão; contas, configurações e dados são preservados.

**Instalações antigas / atualização manual**: extraia o pacote novo em outra pasta e execute `install-service.ps1` uma vez como administrador. Caminhos de instalação e dados, portas, variáveis e conta de serviço são preservados por padrão. Somente opções explícitas, como a porta, substituem os valores existentes; migração de diretórios é separada. Depois disso, use o painel para atualizar.

Somente SYSTEM e administradores podem gravar os arquivos do programa. A pasta de trabalho é `<pasta de instalação>\.service-update`; nenhum serviço permanente é adicionado. Use `AGENT2API_WINDOWS_UPDATE=0` no ambiente do serviço para desativar a opção. Contas personalizadas, links de diretório, caminhos de rede e ambientes gerenciados por jobs externos continuam com atualização manual, sem elevação automática. Falhas na substituição restauram os arquivos antigos; falhas na inicialização preservam logs e backups sem reverter o banco de dados.

> **Duas armadilhas específicas do Windows que o script já resolve**:
> o diretório de trabalho de um processo de serviço é `C:\Windows\system32`, não a pasta do exe — o diretório da UI é localizado a partir do caminho do exe, então nada muda; o diretório de dados é gravado explicitamente na entrada de registro do serviço como `AGENT2API_PROXY_HOME` (sem isso os dados cairiam em `C:\Windows\system32\config\systemprofile` do LocalSystem, onde ninguém acharia).
> Um serviço não tem console, então os logs também vão para o arquivo `C:\ProgramData\Agent2API\logs\server.log`.

### Linux (systemd)

```bash
tar -xzf agent2api-server-linux-amd64.tar.gz
cd agent2api-server-linux-amd64      # ou o nome do diretório extraído
sudo bash install.sh
```

Por padrão, o script executa o serviço com a sua **conta de login atual** (não cria uma conta sem login separada; usa automaticamente o usuário do `sudo`, ou `root` se executado diretamente como root; também é possível indicar outro usuário existente com `sudo bash install.sh --user <usuario>`). Ele instala o programa em `/opt/agent2api`, coloca os dados em `/var/lib/agent2api`, escreve a configuração em `/etc/agent2api/agent2api.env` e instala a unidade systemd com `enable + start`.

A permissão de escrita fica restrita ao diretório de dados e ao diretório home desse usuário (o diretório do programa, os caminhos do sistema e os diretórios de outros usuários permanecem somente leitura). Assim, **troca remota de conta de cliente, configuração remota de clientes, instalação de MCP/Skill e coleta direta de uso** funcionam imediatamente. Se precisar de isolamento total, use Docker.

```bash
# Atualizar (mantém dados e configuração; binário antigo vira .bak; instalações isoladas antigas migram automaticamente para sua conta de login)
sudo bash install.sh --upgrade

# Desinstalar (mantém os dados); com --purge apaga dados e configuração (nunca remove contas pessoais)
sudo bash install.sh --uninstall

# Administração do dia a dia
systemctl status agent2api
systemctl restart agent2api
journalctl -u agent2api -f
```

Início no boot, reinício automático após travamento (`Restart=always`) e desligamento gracioso no SIGTERM (espera as requisições em andamento, então conexões SSE longas não são cortadas) já vêm configurados. Depois de editar `/etc/agent2api/agent2api.env`, rode `systemctl restart agent2api`.

> **Atualização systemd com um clique**: instalações padrão incluem o programa de atualização restrito. Após confirmar no painel, ele baixa, valida independentemente o checksum oficial, faz backup e substitui os arquivos, reinicia e confirma o novo serviço. A conta do serviço, as contas e as configurações são preservadas, e os arquivos do programa permanecem protegidos pelo root.
>
> Instalações antigas com a conta isolada `agent2api` continuam podendo usar a atualização com um clique; para migrar automaticamente para sua conta de login atual e liberar os recursos remotos de cliente, baixe o novo pacote do servidor e execute `sudo bash install.sh --upgrade` uma vez na pasta extraída (todas as contas e configurações são preservadas). Contas de serviço ou caminhos personalizados fora dos modos gerenciados não são sobrescritos; mantenha seu procedimento de implantação. Use `AGENT2API_SYSTEMD_UPDATE=0` para desativar a opção no painel, ou desative `agent2api-updater.socket` para desativar o componente. `AGENT2API_SELF_UPDATE` continua exclusivo do Docker.
>
> O componente usa um socket local, sem abrir portas de rede. As políticas de publicação e os dados de verificação vêm somente do site oficial. Se a validação independente precisar de um proxy, configure `HTTPS_PROXY` em `/etc/agent2api/updater.env`. Falhas na substituição restauram os arquivos antigos. Se a nova inicialização não for confirmada, os arquivos de recuperação ficam em `/opt/agent2api/.before-update-*` e a falha é informada; o banco de dados nunca é revertido automaticamente.

### Depois de instalar

`/` é a página inicial pública. O único endereço para entrar no painel de administração pela web é `/shifufadmin`. Se você definiu `AGENT2API_PANEL_PORT`, use essa porta no endereço abaixo.

```
http://<IP do servidor>:3065/shifufadmin
```

1. Se já houver administrador, entre com a conta e a senha. Se não houver administrador e uma chave de gateway estiver configurada, aparece por padrão o formulário de chave, que aceita uma chave válida e sem restrições de permissões no navegador. Se nenhum dos dois estiver configurado, a autenticação padrão exibe o formulário de cadastro. Nesse caso, com `AGENT2API_ALLOW_NO_KEY=1`, o endereço `/shifufadmin` abre diretamente o painel de administração. Ainda é possível cadastrar o administrador em `/shifufadmin?setup=1`.
2. Depois de entrar, crie uma API key para o cliente na página "Gateway Keys" ou use uma chave existente
3. Aponte o `base_url` do cliente para `http://<IP do servidor>:3065/v1` e use a chave de gateway escolhida como `api_key`

Enquanto não houver administrador, inclusive após uma redefinição, use o link de cadastro ou abra `/shifufadmin?setup=1` diretamente. O endpoint público `POST /api/panel/setup` mantém as verificações de cadastro existentes e dispensa a validação prévia da chave de gateway.

> ⚠️ **`/v1/*` recusa o serviço enquanto não existir uma chave** (fail-closed). Isso é proposital: a forma servidor escuta em `0.0.0.0`, e expor a cota do upstream para a rede inteira sem chave não é aceitável.

### Implantação sem interação

Tanto o administrador quanto a chave de gateway podem ser predefinidos por variáveis de ambiente, dispensando os passos manuais no navegador:

| Variável | Descrição |
| --- | --- |
| `AGENT2API_ADMIN_USER` + `AGENT2API_ADMIN_PASSWORD` | Predefine o administrador (senha em texto puro, convertida para bcrypt na inicialização); `AGENT2API_ADMIN_PASSWORD_HASH` aceita um hash pronto |
| `AGENT2API_PROXY_API_KEY` | Predefine uma chave de gateway e dispensa "criar a primeira no painel". Sem administrador, mostra por padrão o formulário de login por chave |
| `AGENT2API_PROXY_HOME` | Diretório de dados |
| `AGENT2API_HOST` / `AGENT2API_PROXY_PORT` | Endereço de escuta (padrão `0.0.0.0`) / porta (padrão `3065`) |
| `AGENT2API_TLS_CERT` / `AGENT2API_TLS_KEY` | Caminhos da cadeia de certificados PEM e da chave privada sem senha. Defina ambos para usar HTTPS no gateway e no painel sem mudar as portas. Deixe ambos vazios para usar HTTP. Se faltar um ou a leitura falhar, o servidor não inicia. |
| `AGENT2API_TRUSTED_PROXIES` | Lista branca de IPs/CIDRs de proxies reversos confiáveis separados por vírgula (ex.: `127.0.0.1/32,10.0.0.0/8`). Vazia por padrão (cabeçalhos de encaminhamento são ignorados); quando o par direto corresponde, o IP do cliente é resolvido da direita para a esquerda em `X-Forwarded-For` |
| `AGENT2API_GATEWAY_MAX_BODY_BYTES` | Tamanho máximo do corpo de uma requisição de inferência em bytes (inteiro positivo, sem limite por padrão). Requisições maiores recebem HTTP 413. |
| `AGENT2API_PANEL_PORT` | Separa o painel em outra porta: o plano de gerenciamento escuta nela e a porta principal serve apenas `/v1/*` |
| `AGENT2API_ALLOW_NO_KEY` | `1` desativa o fail-closed (somente redes internas) |
| `AGENT2API_LOG_FILE` | Caminho do arquivo de log; padrão `{diretório de dados}/logs/server.log` |
| `AGENT2API_VERBOSE` | `1` ativa o log de debug |
| `AGENT2API_BUN_PATH` | Caminho absoluto de um executável Bun local (1.2.0+) para plugins de script de terceiros; tem prioridade sobre as configurações da interface |
| `AGENT2API_AGY_MAX_POOLED_PROCS` | Limite do pool de processos ociosos do Antigravity `agy acp` (padrão `4`, faixa 0–64; `0` encerra processos ociosos logo após o uso) |
| `AGENT2API_AGY_IDLE_TTL_SECS` | Tempo limite de ociosidade para reciclagem de processos Antigravity `agy acp` (segundos, padrão `180`, faixa 10–3600) |

**HTTPS**

- A porta passa a aceitar apenas HTTPS. Conexões HTTP são encerradas sem redirecionamento. Troque `http://` por `https://` nos favoritos do navegador, nos clientes de IA e no aplicativo móvel. Para agentes locais que usam `https://127.0.0.1`, o cliente precisa confiar no certificado e o certificado deve cobrir esse IP.
- O servidor verifica os arquivos a cada 30 segundos. No Unix, envie `SIGHUP` para verificar imediatamente. Só um par válido é aplicado às novas conexões. Em caso de falha, o servidor mantém o certificado anterior e tenta novamente sem interromper conexões abertas. No Docker, monte o diretório inteiro de certificados em modo somente leitura (por exemplo, `./certs:/tls:ro`) para que o contêiner veja os arquivos substituídos na renovação.
- No Linux, por padrão, o `install.sh` executa o serviço systemd com a conta do usuário conectado. Se essa conta não puder ler os diretórios `/etc/letsencrypt/live` ou `archive` do Certbot, copie a cadeia e a chave após cada renovação para um diretório dedicado que o serviço possa ler, como `/etc/agent2api/tls`. Restrinja a leitura da chave privada. Somente o modo HTTPS trata `SIGHUP`. No modo HTTP, o sinal encerra o processo por padrão.

No Linux coloque-as em `/etc/agent2api/agent2api.env`; no Windows edite a chave de registro do serviço `HKLM\SYSTEM\CurrentControlSet\Services\Agent2API\Environment` (o `install-service.ps1` grava as configurações básicas e, nas execuções seguintes, preserva as existentes, alterando apenas as opções informadas explicitamente como parâmetros).

> **Contas não podem ser predefinidas**: elas exigem leitura de QR code / código por SMS / credenciais coladas, o que é decidido pelos protocolos do upstream — não há como contornar. Para implantação em massa, copie um **diretório de dados** já configurado (o banco SQLite e o `account.key` ficam lado a lado) e as contas vão junto.

**Verificação de integridade da resposta do Trae (desktop / servidor / Docker)**: ativada por padrão. Somente ao investigar falsos positivos de compatibilidade, defina `AGENT2API_TRAE_NO_REQUIRE_TERMINAL=1` no ambiente do processo do gateway (`true`, `yes` e `on` também são aceitos) e reinicie o gateway para que o plugin herde o novo ambiente. Desativá-la pode voltar a aceitar respostas parciais sem o sinal de conclusão do upstream como bem-sucedidas; remova a variável e reinicie para restaurar a verificação. Essa opção exige o pacote de provedores que contém esta correção.

## Docker

Este fork removeu os fluxos do GitHub Actions. Compile a imagem na raiz do código da versão desejada. Confira a versão da tag publicada antes de usar `ghcr.io/shifuf/agent2api`.

```bash
docker build -t agent2api:local .
```

O Compose do repositório aceita `AGENT2API_IMAGE` (padrão `ghcr.io/shifuf/agent2api`) e `AGENT2API_VERSION` (padrão `latest`). As variáveis selecionam a imagem e não são passadas ao aplicativo. Baixe e implante:

```bash
docker compose up -d --pull always --no-build
AGENT2API_VERSION=beta docker compose up -d --pull always --no-build
```

```bash
docker run -d --name agent2api --restart unless-stopped \
  -p 3065:3065 -v ./data:/data \
  ghcr.io/shifuf/agent2api:latest
```

Abra `http://<host>:3065/shifufadmin` e siga o modo de administrador, chave ou cadastro descrito acima. Após entrar, gerencie as chaves dos clientes na página "Gateway Keys". `http://<host>:3065/v1` é o endpoint compatível com OpenAI (sem nenhuma chave ele recusa o encaminhamento). Todo o estado (banco SQLite / configuração / logs) fica em um único volume `./data`.

Para quem usa compose (há imagens amd64 e arm64):

```yaml
services:
  agent2api:
    image: ghcr.io/shifuf/agent2api:latest
    container_name: agent2api
    restart: unless-stopped
    ports:
      - "3065:3065"
    volumes:
      - ./data:/data
```

Variáveis de ambiente (todas opcionais):

| Variável | Descrição |
| --- | --- |
| `AGENT2API_ADMIN_USER` + `AGENT2API_ADMIN_PASSWORD` | Predefine o administrador e a senha (em texto puro, convertida em hash na inicialização). Sem administrador, use o link de cadastro ou `/shifufadmin?setup=1` |
| `AGENT2API_PANEL_PORT` | Painel em porta separada: ao definir, o painel (interface + `/api/*`) escuta só nessa porta e basta mapear a porta principal publicamente para manter o plano de gerenciamento interno (vincule a porta do painel ao loopback, como `127.0.0.1:3066:3066`) |
| `AGENT2API_HOST` / `AGENT2API_PROXY_PORT` | Endereço de escuta (padrão `0.0.0.0`) / porta (padrão `3065`) |
| `AGENT2API_TLS_CERT` / `AGENT2API_TLS_KEY` | Caminhos da cadeia de certificados PEM e da chave privada sem senha. Defina ambos para usar HTTPS no gateway e no painel sem mudar as portas. Deixe ambos vazios para usar HTTP. Se faltar um ou a leitura falhar, o servidor não inicia. |
| `AGENT2API_TRUSTED_PROXIES` | Lista branca de IPs/CIDRs de proxies reversos confiáveis separados por vírgula (ex.: `127.0.0.1/32,10.0.0.0/8`). Vazia por padrão (cabeçalhos de encaminhamento são ignorados); quando o par direto corresponde, o IP do cliente é resolvido da direita para a esquerda em `X-Forwarded-For` |
| `AGENT2API_GATEWAY_MAX_BODY_BYTES` | Tamanho máximo do corpo de uma requisição de inferência em bytes (inteiro positivo, sem limite por padrão). Requisições maiores recebem HTTP 413. |
| `AGENT2API_ALLOW_NO_KEY` | `1` desativa o fail-closed (serve `/v1` mesmo sem chave configurada — só para redes internas) |
| `AGENT2API_CAPTCHA_ENABLED` | Widget de verificação humana na tela de login: `1` ativado (padrão), `0` desativado |
| `TZ` | Fuso horário do processo do contêiner (padrão `Asia/Shanghai`). Cortes diários de relatório/registro de requisições, aquecimento de contas, relatório diário de créditos, janelas de uso/limite de chaves e retenção de logs seguem esse valor. Fora da China, defina explicitamente (ex.: `UTC`); alterá-lo desloca todos esses limites diários |
| `AGENT2API_SELF_UPDATE` | Atualização interna: este fork usa `0` por padrão; atualize pelo Compose com sua própria imagem. Configure sua fonte de Release antes de habilitar explicitamente com `1` |
| `AGENT2API_IMAGE_CACHE_MB` | Limite do cache em memória de download das imagens geradas (MiB, padrão `128`, faixa 8–4096). Valores inválidos ou fora da faixa voltam ao padrão |
| `AGENT2API_IMAGE_COMPRESS_CACHE_MB` | Limite do cache em memória do resultado da compactação de imagens de sessão (MiB, padrão `128`, faixa 8–4096, mesmas regras) |
| `AGENT2API_AGY_MAX_POOLED_PROCS` | Limite do pool de processos ociosos do Antigravity `agy acp` (padrão `4`, faixa 0–64; `0` encerra processos ociosos logo após o uso) |
| `AGENT2API_AGY_IDLE_TTL_SECS` | Tempo limite de ociosidade para reciclagem de processos Antigravity `agy acp` (segundos, padrão `180`, faixa 10–3600) |

A imagem e o arquivo Compose do repositório usam `TZ=Asia/Shanghai` por padrão. Altere pelo arquivo `.env` do Compose ou com `docker run -e TZ=UTC`. No Linux, para seguir o fuso do host, monte `/etc/localtime:/etc/localtime:ro` em modo somente leitura e defina `TZ=:/etc/localtime`. Um `TZ` com nome explícito tem prioridade sobre esse mount. Preserve o fuso existente durante a atualização para manter os cortes diários dos relatórios e logs.

As atualizações de software e plugins consultam versões e baixam pacotes somente pelo [site oficial do Agent2API](https://agent2api.dev/downloads). Fontes personalizadas e aceleradores do GitHub não são mais aceitos, e nenhum token do GitHub é necessário. O proxy de saída para acessar o site pode ser escolhido nas configurações de atualização.

Para compilar do código, clone este repositório e execute `docker compose up -d --build --pull never`. O Dockerfile instala dependências pelos lockfiles e recompila a interface. A imagem final contém o gateway e o painel, sem as toolchains Node ou Rust.

### Migrar um contêiner upstream para este fork

Confirme que a imagem pode ser baixada ou ajuste os comandos para uma imagem local. O exemplo considera Linux, um contêiner `agent2api` criado com `docker run`, porta `3065:3065`, `AGENT2API_PROXY_HOME=/data` e bind mount `/www/server/panel/data:/data`. Confira o mount real; o diretório atual não revela onde o antigo `./data` foi resolvido:

```bash
docker inspect --format '{{.Config.Image}}{{println}}{{range .Mounts}}{{println .Type .Source "->" .Destination}}{{end}}' agent2api
```

Preserve todo o diretório de dados, incluindo `agent2api.db`, eventuais arquivos `-wal` / `-shm`, `account.key`, `update-token.key`, `cloud-sync.key`, plugins e configurações antigas. Se o contêiner antigo define `AGENT2API_ACCOUNT_KEY`, mantenha exatamente o mesmo valor: uma chave válida no ambiente tem prioridade sobre `account.key`. Não gere uma chave substituta. Os comandos salvam somente essa variável em um arquivo protegido, sem mostrá-la no terminal. Preserve também outras variáveis personalizadas, portas, redes e mounts adicionais.

O novo contêiner usa uma cópia em diretório separado; o original continua disponível para o antigo. `/www/server/panel/data` também pode pertencer ao painel do servidor, portanto não mova, sobrescreva nem esvazie esse diretório. A cópia e o arquivo de backup podem conter outros arquivos; proteja o diretório de migração e o arquivo de chave como backups sensíveis. Execute em um **Bash como root** no servidor e substitua o marcador da imagem. Primeiro faça o pull; depois pare o contêiner antigo, copie e arquive os dados. Qualquer falha interrompe a sequência. Reserve espaço para a cópia e o arquivo; a indisponibilidade inclui cópia, backup e inicialização.

```bash
set -euo pipefail
umask 077
NEW_IMAGE='ghcr.io/shifuf/agent2api:sha-<PUBLISHED_FULL_40_CHARACTER_SHA>'
SOURCE_DATA='/www/server/panel/data'
test "$(docker inspect --format '{{range .Mounts}}{{if eq .Destination "/data"}}{{.Source}}{{end}}{{end}}' agent2api)" = "$SOURCE_DATA"
test -d "$SOURCE_DATA"
docker pull "$NEW_IMAGE"

STAMP=$(date +%Y%m%d-%H%M%S)
MIGRATION_DIR="/opt/agent2api/migrations/$STAMP"
FORK_DATA="$MIGRATION_DIR/data"
OLD_CONTAINER="agent2api-before-fork-$STAMP"
test ! -e "$MIGRATION_DIR"
mkdir -p "$FORK_DATA"
chmod 700 "$MIGRATION_DIR"
printf '%s\n' "$OLD_CONTAINER" > "$MIGRATION_DIR/old-container-name.txt"
docker inspect --format 'container={{.Id}} image={{.Config.Image}} imageId={{.Image}}' agent2api > "$MIGRATION_DIR/container-image.txt"
docker inspect --format '{{range .Config.Env}}{{println .}}{{end}}' agent2api |
  sed -n '/^AGENT2API_ACCOUNT_KEY=/p' > "$MIGRATION_DIR/account-key.env"

docker stop --time 60 agent2api
cp -a -- "$SOURCE_DATA/." "$FORK_DATA/"
tar --numeric-owner -cpf "$MIGRATION_DIR/data-before-fork.tar" -C "$FORK_DATA" .
tar -tf "$MIGRATION_DIR/data-before-fork.tar" >/dev/null
docker rename agent2api "$OLD_CONTAINER"
docker run -d --name agent2api --restart unless-stopped \
  -p 3065:3065 \
  --env-file "$MIGRATION_DIR/account-key.env" \
  -e AGENT2API_SELF_UPDATE=0 \
  -e AGENT2API_CAPTCHA_ENABLED=1 \
  -v "$FORK_DATA:/data" \
  "$NEW_IMAGE"
printf 'old_container=%s\nmigration_dir=%s\n' "$OLD_CONTAINER" "$MIGRATION_DIR"
```

Guarde o `migration_dir` exibido no final. Se a cópia ou o arquivamento falhar, o contêiner antigo ainda não foi renomeado: execute `docker start agent2api` para restaurar o serviço antes de investigar a falha. Não continue os comandos de substituição. Manter o contêiner antigo preserva sua camada gravável; se o painel o atualizou internamente, isso restaura o programa original com mais precisão do que baixar sua antiga tag.

Após iniciar, confira `/health`, contas, credenciais, Keys, plugins e grupos de roteamento no painel. Contas e Keys são preservadas; modelos públicos gerenciados são migrados para grupos conforme descrito acima. O catálogo upstream gerencia fontes sem publicar modelos automaticamente. Confira a migração em Roteamento e crie ou ative grupos conforme necessário, mantendo os IDs anteriores dos clientes. Teste uma solicitação real com uma Key existente; apenas o health check não confirma a recuperação. Nas próximas atualizações, mantenha o mount de `data` no diretório exibido e `AGENT2API_SELF_UPDATE=0`.

Para voltar, substitua o marcador do diretório de migração pelo caminho registrado. Pare o novo contêiner e inicie o antigo preservado. Os dados originais não foram atualizados pelo fork, portanto nenhum banco precisa ser sobrescrito:

```bash
set -euo pipefail
MIGRATION_DIR='/opt/agent2api/migrations/<MIGRATION_TIMESTAMP>'
OLD_CONTAINER=$(cat "$MIGRATION_DIR/old-container-name.txt")
docker container inspect "$OLD_CONTAINER" >/dev/null
STAMP=$(date +%Y%m%d-%H%M%S)
if docker container inspect agent2api >/dev/null 2>&1; then
  docker stop --time 60 agent2api
  docker rename agent2api "agent2api-fork-stopped-$STAMP"
fi
docker rename "$OLD_CONTAINER" agent2api
docker start agent2api
```

Preserve o contêiner antigo, o diretório original, `data-before-fork.tar` e `account-key.env`. Não execute as duas instâncias ao mesmo tempo. Se optar por atualizar o diretório original diretamente, a reversão exige todos os dados anteriores e a chave original, além do programa antigo: por exemplo, o schema 22 de `3.3.0-beta.5/.6` sobe para o schema 24 em `3.4.2`, e programas antigos recusam bancos mais novos. No Compose, também pare o serviço, faça backup e copie os dados para um diretório separado; depois altere imagem, mount e `AGENT2API_SELF_UPDATE`, preservando a configuração original do Compose para reversão.

### Uso de memória

O gateway da imagem (alvos Linux) já vem com o alocador jemalloc embutido. Em execuções longas e com vários encaminhamentos de contas em paralelo ele fragmenta bem menos que o alocador do sistema, e o RSS deixa de subir aos poucos — que é justamente onde máquinas com pouca memória costumam travar ou ser mortas por OOM.

Em máquinas com pouca memória, vale limitar a memória do contêiner: ao ultrapassar, o kernel mata o processo e o `restart: unless-stopped` o levanta de novo — o resultado é "um reinício" em vez de derrubar o host (ou outros serviços na mesma máquina).

```bash
# docker run
docker run -d --name agent2api --restart unless-stopped --memory=1g \
  -p 3065:3065 -v ./data:/data \
  ghcr.io/shifuf/agent2api:latest
```

No compose, adicione `mem_limit: 1g` ao serviço (há um exemplo comentado no `docker-compose.yml`); em swarm ou `docker compose --compatibility`, use `deploy.resources.limits.memory`. Encare o 1g como ponto de partida e ajuste à sua concorrência.

Os dois caches de imagem mantidos em memória podem ser reduzidos por variável de ambiente (128 MiB cada por padrão): `AGENT2API_IMAGE_CACHE_MB` (cache de download das imagens geradas) e `AGENT2API_IMAGE_COMPRESS_CACHE_MB` (cache do resultado da compactação de imagens de sessão). Valores inválidos ou fora da faixa voltam ao padrão e nunca impedem a inicialização.

Ajustes de alocador glibc como `MALLOC_ARENA_MAX=2` só fazem sentido em builds **sem** jemalloc (imagens antigas, servidor compilado por você, desktop); esta imagem não precisa disso.

**Diferenças de recursos no painel web** (decorrem de "não haver cliente de desktop local"): login pela web (WorkBuddy / Qoder / Cline), código por SMS e credenciais coladas funcionam plenamente; logins pela web que exigem callback nesta máquina (AutoClaw / CatPaw / Accio / CodeArts / Trae) e a "importação do estado de login local" não estão disponíveis — use credenciais coladas. Com o desktop e a opção de expor o painel ativadas, abrir no navegador mostra as mesmas diferenças: uma interface, um conjunto de regras.

### Atualização dentro do contêiner (opcional)

Este fork usa `AGENT2API_SELF_UPDATE=0` por padrão. Atualize com `docker compose up -d --pull always --no-build`, preservando `./data`. O código em execução corresponde à tag da imagem e seus recursos não são substituídos por um Release upstream.

Se precisar de atualizações internas, defina explicitamente `AGENT2API_SELF_UPDATE=1` e aponte `WORKBUDDY_UPDATE_REPO` / `WORKBUDDY_UPDATE_API_BASE` para sua própria fonte de releases. O painel baixa `agent2api-server-linux-<arch>.tar.gz`, verifica `.sha256`, substitui o executável e `ui/` e usa a política restart para iniciar o novo processo.

O mesmo `agent2api-server-linux-<arch>.tar.gz` também é o pacote de instalação do [servidor Linux](#linux-systemd): os itens `agent2api-server` e `ui/` são exatamente o que a cadeia de atualização lê pelo nome, e ele ainda traz `install.sh` / `agent2api.service` / `agent2api.env.example`. A cadeia de atualização lê apenas os dois primeiros (o resto é descartado — veja `selfupdate::extract_bundle`), então um artefato serve aos dois propósitos: extrair e substituir dentro do contêiner, extrair e rodar `install.sh` em máquina física.

Atenção ao custo: depois de uma atualização interna, a tag da imagem e a versão realmente em execução **divergem** (`docker inspect` continua mostrando a tag antiga), e `docker compose pull && up -d` recria o contêiner na versão embutida na imagem. Se você quer versões fixas, deixe esse caminho desativado.

## Verificação e conexão do cliente

Com o gateway no ar, use curl para confirmar a conectividade (coloque em `model` qualquer nome que exista de fato em `GET /v1/models`):

```bash
curl http://127.0.0.1:3065/health
curl http://127.0.0.1:3065/v1/models

curl http://127.0.0.1:3065/v1/chat/completions \
  -H 'Content-Type: application/json' \
  -d '{"model":"deepseek-v4.1-flash","messages":[{"role":"user","content":"你好"}],"stream":true}'
```

Exemplo de integração de cliente (SDK de Python):

```python
from openai import OpenAI

client = OpenAI(base_url="http://127.0.0.1:3065/v1", api_key="sk-local")
resp = client.chat.completions.create(
    model="deepseek-v4.1-flash",     # o provedor que tiver o modelo — veja GET /v1/models
    messages=[{"role": "user", "content": "你好"}],
)
print(resp.choices[0].message.content)
```

**Páginas no navegador** (uma interface web própria, …) que chamam este endpoint com `fetch` esbarram no preflight cross-origin — o gateway **não** responde CORS por padrão, então o preflight cai na verificação de API key e recebe 401. Duas saídas: ① ative "Segurança → Acesso cross-origin do gateway" nas Configurações (origem `*`; com `*` qualquer página pode acionar o seu gateway, então configure também uma "Gateway Key"); ② coloque a página na mesma origem — sirva-a de um pequeno servidor estático local que faz proxy reverso de `/v1` para `127.0.0.1:3065`.

<a id="acesso-pela-rede-local"></a>

## Acesso pela rede

O aplicativo desktop escuta apenas em `127.0.0.1` por padrão. Em "Configurações → Gateway → Acesso pela rede", ative "Permitir que outros dispositivos acessem o gateway" para escutar em todas as interfaces IPv4 (`0.0.0.0`). **Isso não restringe o acesso à rede local nem expõe o gateway automaticamente à internet**. O alcance real depende de rotas, encaminhamento de portas e firewall. A interface exibe separadamente os endereços da API e do painel web desta máquina. Use um endereço alcançável pelo dispositivo que vai se conectar; o endereço exibido não garante acesso pela internet. É necessário registrar um administrador do painel antes. A API de gerenciamento exige uma sessão de administrador ou chave do gateway; chamadas à API exigem uma chave ativa, criada automaticamente como padrão se necessário. O painel web fica desativado por padrão. Alterar qualquer uma das opções exige reiniciar o aplicativo.

Os pacotes desktop incluem os recursos `ui/` do painel web. Ao ativar "Também expor o painel de gerenciamento web", dispositivos que alcançam o gateway podem abrir o painel no navegador e entrar. O alcance de acesso é o mesmo do gateway. Desativar essa opção apenas interrompe o fornecimento da interface web; o encaminhamento da API e o gerenciamento desktop local continuam disponíveis. **A janela desktop usa uma sessão local independente e não exige um login web adicional**. O acesso pelo navegador exige uma conta de administrador.

### Proxy reverso (Nginx)

Ao expor o painel ou o gateway atrás do Nginx, aumentar apenas `proxy_read_timeout` não basta:

- **Desative buffering e gzip em `/api/panel/events`**: o servidor envia um heartbeat a cada 15 segundos e já define `X-Accel-Buffering: no` e `Cache-Control: no-cache, no-store, no-transform`, mas se o Nginx estiver com `gzip on` (ou houver uma CDN/proxy à frente comprimindo ou fazendo buffer), os pequenos blocos SSE podem ficar retidos até o frontend expirar e reconectar em loop.
- **Encaminhe `/health` sem alterações**: o painel verifica periodicamente o JSON retornado por `/health`. Se o proxy bloquear, reescrever ou deixar de encaminhar `/health`, o aviso de desconexão aparecerá repetidamente no topo. Em implantações com portas separadas (`AGENT2API_PANEL_PORT`), a porta do painel também serve `/health` (versões `3.6.3` e anteriores não montavam `/health` na porta do painel, exigindo encaminhar `location = /health` para a porta do gateway no proxy reverso do painel).
- **Preservar o IP real do cliente (opcional)**: por padrão, o gateway usa apenas o endereço TCP direto e ignora `X-Forwarded-For` / `X-Real-IP` para evitar falsificação. Atrás do Nginx ou outro proxy reverso, defina `AGENT2API_TRUSTED_PROXIES` no processo do gateway (por exemplo `127.0.0.1/32` na mesma máquina, ou o CIDR da rede do proxy; cadeias com múltiplos saltos são removidas da direita para a esquerda, e `X-Real-IP` não é usado isoladamente). Inclua apenas endereços de proxy sob seu controle.

Configuração de referência:

```nginx
location / {
    proxy_pass http://127.0.0.1:3065;
    proxy_http_version 1.1;
    proxy_set_header Host $host;
    proxy_set_header X-Real-IP $remote_addr;
    proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
    proxy_set_header X-Forwarded-Proto $scheme;
    proxy_set_header Upgrade $http_upgrade;
    proxy_set_header Connection $http_connection;
    proxy_read_timeout 3600s;
    proxy_send_timeout 3600s;
}

# Fluxo SSE do painel: desative buffer e gzip para enviar heartbeats imediatamente
location = /api/panel/events {
    proxy_pass http://127.0.0.1:3065;
    proxy_http_version 1.1;
    proxy_set_header Connection "";
    proxy_set_header Host $host;
    proxy_set_header X-Real-IP $remote_addr;
    proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
    proxy_set_header X-Forwarded-Proto $scheme;
    proxy_buffering off;
    proxy_cache off;
    gzip off;
    proxy_read_timeout 3600s;
    proxy_send_timeout 3600s;
}
```

> Se houver outra CDN, WAF ou proxy reverso à frente do Nginx, desative também o buffering e a compressão para `/api/panel/events` (e para os endpoints de streaming em `/v1/`).

## Celular

Há três formas — escolha a que precisar:

| Forma | Como instalar | Indicada para |
| --- | --- | --- |
| **Navegador / PWA** | Abra `/m` no navegador do celular; opcionalmente "Adicionar à tela inicial" | Consulta rápida, sem instalar nada, opção mais simples no iPhone |
| **APK Android** | Instale `Agent2API-<versão>.apk` pela [página de downloads](https://agent2api.dev/downloads) ou pelo Release | Ícone na tela inicial, tela cheia, vários servidores |
| **IPA iOS** | Instale `Agent2API-<versão>.ipa` pela [página de downloads](https://agent2api.dev/downloads) ou pelo Release (não assinado — você reassina) | Ícone na tela inicial, tela cheia |

As três rodam o mesmo código de interface. A diferença é quem serve a página: o PWA é servido pelo gateway (então "também expor o painel de gerenciamento web" precisa estar ligado), enquanto o APK / IPA levam a interface dentro do pacote (então conseguem abrir a interface offline e não precisam dessa opção).

### Pré-requisitos (por forma)

**Desktop (Windows / macOS / Linux)**: ative primeiro o acesso pela rede. Navegador / PWA também exige o painel web.

1. "Configurações → Gateway → Acesso pela rede → Permitir que outros dispositivos acessem o gateway" — permite conexões de outros dispositivos, conforme as configurações de rede e firewall. Registre um administrador do painel antes; uma chave padrão será criada automaticamente se não houver nenhuma chave do gateway ativa.
2. "Configurações → Gateway → Acesso pela rede → também expor o painel de gerenciamento web" — serve a pasta estática `ui/`. **Necessária para a forma navegador / PWA** (`/m` é servido pelo gateway, então retorna 404 enquanto esta opção estiver desligada). **O APK / IPA não precisam dela** (a interface está no pacote), mas ainda precisam da opção 1 — sem ela o gateway escuta apenas em `127.0.0.1` e o celular não alcança.

Ambas exigem reinício para valer.

**Servidor / Docker**: nenhuma opção extra — as duas formas já escutam em todos os adaptadores e servem `ui/` por padrão (`AGENT2API_UI_DIR=/app/ui` está fixo no Dockerfile). Basta que a porta do contêiner ou do serviço seja alcançável pela rede local. Se você definiu `AGENT2API_HOST=127.0.0.1` manualmente, mude para `0.0.0.0`; se `AGENT2API_UI_DIR` apontar para um diretório inexistente, o painel retorna 404 mas a API continua funcionando.

### Abrir no celular (navegador / PWA)

`http://<IP da rede local da máquina que roda o gateway>:3065/m`

No desktop, é o endereço mostrado no painel de configurações acima (por exemplo `192.168.1.23`) — troque o `/v1` final por `/m`. Para Docker / servidor use o IP da rede local do host e a porta mapeada.

Quando a autenticação é necessária, você será redirecionado para `/shifufadmin?next=%2Fm` sem uma sessão e voltará à interface móvel após entrar. Se houver administrador, use a senha. Sem administrador e com uma chave configurada, aparece por padrão o formulário de chave, que aceita uma chave válida e sem restrições de permissões. Sem ambos, a autenticação padrão exibe o formulário de cadastro. Se nenhum dos dois estiver configurado e `AGENT2API_ALLOW_NO_KEY=1` estiver definido, `/m` abre diretamente a página de administração móvel. Para criar um administrador, use o link de cadastro ou `/shifufadmin?setup=1&next=%2Fm`.

### Instalar o APK (Android)

Na primeira execução aparece uma tela "Servidores". São três passos:

1. Toque em "Adicionar" e informe o `IP ou domínio:porta` do gateway (por exemplo `192.168.1.23:3065`). O protocolo pode ser `http://` ou `https://` (http é assumido se omitido); sem porta, http usa 3065 e https usa a 443 padrão;
2. Toque em "Conectar e salvar" — ele testa o gateway antes, então endereço errado ou gateway sem acesso pela rede são reportados ali mesmo;
3. Aparece a página de login. Informe a conta de administrador e a senha deste gateway (se ainda não houver administrador, vira "Criar conta de administrador").

**Vários servidores**: toque em "Adicionar" de novo. Cada servidor guarda o próprio login — trocar não exige entrar de novo, e voltar também não. O ponto de entrada é "Configurações → Servidores"; toque em uma linha para trocar. **A página de login também tem "Trocar de servidor"**, então depois de sair da conta (ou ser desconectado) você não precisa entrar de novo só para chegar a essa lista.

**Limitações conhecidas do APK**:

- Sem esquema, usa um endereço `http://` de rede local em texto claro. O risco é "interceptável na mesma rede local"; o gateway em si continua exigindo login de administrador. Para eliminar isso, configure TLS no gateway (HTTPS nativo, proxy reverso ou túnel) e informe um endereço `https://` — o esquema é preservado como digitado, e um certificado inválido faz o teste de conexão falhar na hora.
- A interface segue a versão do APK, não a do gateway. Se uma atualização do gateway adicionar telas novas, é preciso um APK mais novo para vê-las; mudanças apenas de dados não são afetadas.

### Instalar o IPA (iOS)

O `Agent2API-<versão>.ipa` do Release é **não assinado por padrão** — a Apple não permite que desenvolvedores distribuam apps instaláveis livremente, então um pacote não assinado precisa ser reassinado uma vez com o seu Apple ID. Três caminhos:

| Caminho | Requer | Validade |
| --- | --- | --- |
| **AltStore / SideStore / Sideloadly** | Um computador (na primeira vez) + Apple ID gratuito | 7 dias, depois reassinar |
| **Apple Developer Program** | US$ 99/ano, certificado e perfil de provisionamento próprios | 1 ano |
| **App Store / TestFlight** | US$ 99/ano + revisão | Longo prazo |

Para fazer sideload: arraste o `.ipa` para o AltStore (ou SideStore), reassine com seu Apple ID e instale. Contas gratuitas têm limite de 3 apps simultâneos e exigem reassinatura a cada 7 dias.

**Se você só quer consultar o gateway pelo iPhone, basta abrir `/m` no Safari e "Adicionar à tela inicial"** — não precisa do IPA e evita a reassinatura.

**Limitações conhecidas do IPA**:

- **Atualização dentro do app abre o download**: o iOS não permite que um app baixe e instale código executável diretamente, então "Verificar atualizações" nas configurações exibe o botão "Baixar IPA" (baixando o `.ipa` direto da CDN oficial para reassinar via AltStore / SideStore ou certificado próprio) e o link para a página oficial de downloads, em vez de instalar internamente como no Android. A forma PWA atualiza pelo Service Worker — basta recarregar.
- Gateways `http://` em texto claro: o `Info.plist` já relaxa o ATS e declara o uso de rede local. Na primeira conexão o sistema pede "permitir acesso à rede local" — é obrigatório aceitar, senão toda requisição falha sem explicação visível.
- O resto é igual ao APK: a interface segue a versão do pacote e o esquema padrão é http.

### Adicionar à tela inicial (navegador / PWA)

Opcional — dá tela cheia sem barra de endereço. A interface móvel oferece o ponto de entrada em "Configurações → Instalar como app":

- **Android / Chrome**: toque em "Adicionar à tela inicial" nas configurações (abre o diálogo de instalação do sistema); ou use o menu → "Adicionar à tela inicial" / "Instalar app"
- **iOS / Safari**: o Safari não tem API de instalação, então a página de configurações mostra o passo a passo — Compartilhar → "Adicionar à Tela de Início"

Abrir pelo ícone da tela inicial leva direto à página inicial móvel. Quando já está rodando numa janela independente, a página de configurações mostra "Instalado".

Quando há uma nova versão, uma barra "Reiniciar e atualizar" surge na parte de baixo: após a atualização do gateway a nova interface já foi baixada e um toque alterna para ela (ignorar não atrapalha o uso atual — passa a valer na próxima abertura).

> **Por que não há app nativo nem pacote na loja**: a interface móvel sempre fala com um gateway rodando em **outra máquina** (o gateway precisa ler os logins dos clientes daquela máquina e gravar seus arquivos de configuração — não pode rodar num celular). É fundamentalmente "acesso remoto a um serviço HTTP", e o navegador é o veículo certo: autenticação de mesma origem, sem instalação, e atualiza junto com o gateway. A forma PWA acrescenta tela cheia e ícone na tela inicial, então parece um app nativo.
>
> **Service Worker (shell offline) só funciona em `https` ou `localhost`**: o acesso pela rede local usa `http://<IP>`, onde os navegadores não oferecem SW, então a interface móvel não abre offline. É uma restrição de segurança do navegador, não um recurso ausente — no uso normal o gateway está online, então não faz diferença.

### O que pode e não pode fazer

| Recurso | Suporte no celular |
| --- | --- |
| Relatórios e registros | Relatórios, estado das contas, saldos, logs de requisições e de execução |
| Contas e check-in | Adicionar por navegador, SMS ou credenciais conforme o provedor; ativar, renomear, selecionar proxy, atualizar credenciais, limpar limites, excluir, fazer check-in e consultar histórico; administradores podem revelar credenciais salvas |
| Modelos upstream | Buscar e ativar catálogos, gerenciar grupos de Key e modelos de canais personalizados; selecionar explicitamente conta e gateway Key nos testes online; telas de modelos upstream e testes/preços |
| Gateway Keys | Criar, editar, copiar, ativar e excluir; configurar listas de canais/modelos permitidos preservando restrições salvas ocultas |
| Proxies e assinaturas | Gerenciar e testar HTTP / SOCKS5, nós e grupos; adicionar, editar, atualizar e importar assinaturas; sincronizar Clash Verge; baixar, importar e iniciar/parar o kernel na máquina do gateway |
| Roteamento | Criar, editar, compartilhar, importar e pré-visualizar grupos; configurar requisições especiais e tratamento de erros |
| Assistente e chat | Conversa completa, imagens/arquivos, ferramentas, histórico e seleção explícita de Key; chat upstream também disponível, respeitando as permissões da Key selecionada |
| Plugins e tarefas agendadas | Página completa de plugins; criar, editar, ativar e executar instâncias de plugins de tarefas instalados; escrever scripts no desktop ou painel web completo |
| Privacidade e configurações | Mascaramento completo, palavras/regras, limpeza de impressão digital e prévias; prompts condicionais, identificação do cliente, marca e login; retries e timeouts de encaminhamento |
| Sincronização em nuvem | Configurar WebDAV / S3, testar conexões, consultar dados remotos, enviar, baixar e importar a chave de sincronização |
| Ainda exige desktop ou painel web completo | Importação de login local, configurações de takeover, edição de credenciais originais e regras completas de limites, resgate individual de benefícios, edição completa de recursos do modelo, porta e retenção de dados |

A barra lateral do desktop tem uma entrada "Abrir no celular" no rodapé que leva à mesma página.

### Runtimes de plugins e tarefas agendadas

A página de plugins instala diretamente pacotes compatíveis com Magpie / OpenCode v1 e mostra o estado do download do Bun 1.4.2. O runtime é baixado e verificado quando necessário; os plugins compartilham um processo Bun. A instalação e a execução são completas. O antigo diagnóstico com QEMU para arquivos da comunidade não se aplica mais.

As tarefas agendadas usam QuickJS integrado, sem instalar Node.js ou Bun separadamente. Os scripts podem usar HTTP completo nos domínios declarados pelo plugin. Cada redirecionamento é verificado, e destinos locais ou de redes privadas são bloqueados. Notificações exigem a declaração do plugin e a permissão do usuário. As tarefas usam o proxy selecionado na instância; falhas do proxy nunca mudam para conexão direta. Confira a configuração e as permissões antes de ativar ou executar uma tarefa.

### Restaurar a chave de conta do WebDAV ou S3

A sincronização só instala a chave remota quando não há chave de conta local. Se corresponder à `account.key` ou à `AGENT2API_ACCOUNT_KEY` válida, nada muda. Uma chave diferente é recusada para proteger os dados locais excluídos da cópia em nuvem. Restaure em um novo diretório de dados ou migre com um backup completo criptografado; não exclua a chave original.

### Opções de login no painel: OAuth e Cloudflare Turnstile

A nova interface upstream fica em Configurações → Conta → Login externo no desktop e Configurações → Login externo (OAuth) no celular. Registre um administrador e configure client ID, secret do Google / GitHub e o endereço público do painel. Com proxy reverso, use um endereço HTTPS fixo e registre o callback comum `/api/panel/oauth/callback`. Vincule contas ou configure uma lista de e-mails verificados do Google / nomes de usuário do GitHub. Na web, o login pode redirecionar na mesma aba; shells desktop e apps móveis podem abrir o navegador externo, consultar o resultado e trocar um tíquete temporário de uso único por uma sessão administrativa. Este fluxo é independente da configuração antiga abaixo.

As configurações antigas permanecem em Configurações → Conta → Configurações de login existentes no desktop, com editores correspondentes no celular. O OAuth antigo ainda exige origem HTTPS fixa sob seu controle, `/api/panel/oauth/{google|github}/callback` e vínculo explícito pelo Cookie administrativo nessa origem. Só Google `sub` / GitHub `id` numérico autoriza acesso; e-mail igual não basta. Alterar a origem ou client ID remove o vínculo. O fluxo antigo não entrega tíquetes a shells nativos, APKs ou intermediários que bloqueiam cookies; use senha ou configure a nova entrada separadamente. Configurações e vínculos não são migrados nem sobrescritos entre os dois fluxos. Escritas de OAuth, verificação e marca exigem sessão administrativa; uma gateway Key comum não configura métodos de login.

O novo painel Configurações → Conta → Verificação de bots, também disponível no celular, aceita ALTCHA ou Turnstile de mesma origem e controles separados para desktop/web. Informe os hosts reais do widget na lista de permissões. A configuração antiga permanece ativa até salvar a nova configuração do provedor de verificação; depois vale a nova. Alterar apenas os controles de desktop/web não muda o provedor. O procedimento de site estático separado abaixo se aplica apenas ao Turnstile antigo em Configurações de login existentes.

O ALTCHA padrão dispensa serviços externos. O Turnstile exige **um site HTTPS estático separado e sob seu controle**. Não use o host do painel ou do gateway, não encaminhe a API e não armazene cookies do painel nem credenciais nesse site.

1. Baixe o HTML em `/api/panel/turnstile-widget` no painel. Publique-o sem alterações em `/turnstile-widget.html` no site estático, como `text/html`, permitindo a incorporação pelo painel. A URL de download não é a URL do iframe.
2. Crie um widget Turnstile na Cloudflare e autorize o **host do site estático**, não o do painel. O cliente precisa acessar o site estático e `challenges.cloudflare.com`; o gateway precisa acessar este último por HTTPS.
3. Mantenha uma sessão administrativa aberta. Em Configurações → Conta → Configurações de login existentes → Método de verificação do login, selecione Turnstile, informe a site key, a secret key e `https://host` do site estático (sem porta ou caminho). Ative a verificação nesse ambiente e teste o login por senha em uma janela privativa.

O servidor exige sucesso, correspondência exata do host estático e `action=agent2api_panel`. Falhas de rede ou validação não ignoram a verificação nem mudam para ALTCHA. Use a sessão aberta para voltar ao ALTCHA. As chaves públicas de teste da Cloudflare não retornam a ação exigida e não validam o login de produção.

## Continuação de sessão Xingchi e Turn Guard

Em Plugins → Extensões do gateway → Continuação de sessão Xingchi · Turn Guard, selecione contas existentes e salve. A compactação por turnos suporta Responses, Chat Completions e Anthropic. Acima de 85 turnos, o checkpoint mantém pelo menos 30 turnos recentes e a passagem pelo menos 12. Por tokens, somente Responses é suportado, com limite padrão de 260000 e lote de 50000.

O ajuste do servidor 3.6.10 usa o algoritmo original de [xingchi-turn-guard v1.2.0](https://github.com/q80480305/xingchi-turn-guard/tree/30bcbcadda9373ce6117608cc4834d90439ecaed) sob MIT. As opções existentes e as contas selecionadas são preservadas, e novas opções usam valores padrão. Somente a cópia enviada é alterada. O resumo tem limite de caracteres e pode omitir detalhes históricos. Os logs registram estratégia, turnos e checkpoint.
