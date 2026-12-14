<div align="center">

# Agent2API

**Gerencie provedores de IA, contas e modelos em um único gateway**

[简体中文](../README.md) | [English](./README.en.md) | [繁體中文](./README.zh-Hant.md) | [日本語](./README.ja.md) | [한국어](./README.ko.md) | **Português (BR)**

[![license](https://img.shields.io/badge/license-AGPL--3.0-green)](../LICENSE)
[![release](https://img.shields.io/github/v/release/shifuf/Agent2API?include_prereleases)](https://github.com/shifuf/Agent2API/releases/latest)
[![server](https://img.shields.io/badge/server-Linux%20%7C%20Docker-blue)](./install.pt-BR.md)
[![stars](https://img.shields.io/github/stars/shifuf/Agent2API?style=flat&color=yellow)](https://github.com/shifuf/Agent2API/stargazers)

[✨ Principais recursos](#-principais-recursos) • [🚀 Início rápido](#-início-rápido) • [📦 Instalação e implantação](./install.pt-BR.md)

</div>

Esta edição para servidores deriva do [Agent2API](https://github.com/aimod-cc/Agent2API) e mantém a licença AGPL-3.0-only. A administração configura os provedores no painel web. Cada aplicativo usa a URL do gateway, uma chave e um ID público de modelo.

## ✨ Principais recursos

| Recurso | O que você pode fazer no painel |
| --- | --- |
| **Grupos de roteamento** | Publique modelos de vários canais com um único ID. Defina uma ordem de preferência, distribua o tráfego por peso ou dê preferência à mesma conta durante a conversa. |
| **Sincronização de modelos** | Ao consultar um canal salvo no gerenciamento de modelos, os novos modelos entram na lista da conta usada na consulta. Importe os modelos desejados para selecioná-los no roteamento. |
| **Detecção de protocolo** | Ative por canal. Se o provedor rejeitar o endpoint, o gateway pode tentar um protocolo compatível dentro do limite de tentativas. A escolha explícita por modelo tem prioridade. |
| **Alternância e suspensão** | Escolha quais erros permitem repetir a solicitação ou trocar de canal. Ao atingir o limite de falhas consecutivas, o gateway ignora o canal até o fim da suspensão. |
| **Chaves do gateway** | Restrinja canais, contas, grupos, modelos e cotas de uso por aplicativo. As chaves clonadas herdam esses limites. |
| **Rastreamento e custos** | Acompanhe cada tentativa e troca na linha do tempo da solicitação. Confira o consumo de tokens, a taxa de acerto do cache e os multiplicadores de cobrança com os relatórios. |
| **Turn Guard** | Usa o algoritmo original do xingchi-turn-guard antes do envio. Compacta por turnos ou tokens, com resumos de checkpoint e passagem leve por conta. |

Por exemplo, publique três canais na ordem A → B → C com o ID `team-chat`. Se A estiver suspenso, o gateway começa por B. Se B falhar antes de enviar conteúdo, o gateway pode tentar C conforme a política de erros, as tentativas disponíveis e as permissões da chave. O aplicativo continua solicitando `team-chat`.

## 🚀 Início rápido

Este repositório publica o código-fonte por tag de versão. Compile o `agent2api-server` ou crie uma imagem Docker a partir da tag desejada. [📦 Instalação e implantação](./install.pt-BR.md)

| Etapa | Ação |
| --- | --- |
| **Painel web** | Adicione um canal e uma conta. Consulte os modelos do provedor e importe os desejados. |
| **Publicação** | Crie e ative um grupo de roteamento. Gere uma chave do gateway que permita ao aplicativo acessar esse grupo. |
| **Cliente** | Defina a URL base do cliente compatível com OpenAI como `<url-do-gateway>/v1`. Informe a chave do gateway e o ID público do grupo. |

## 📄 Licença

O projeto usa a mesma [GNU Affero General Public License v3.0 (AGPL-3.0)](../LICENSE) do repositório de plugins. Uso, modificação e distribuição, inclusive comerciais, são permitidos conforme a licença. Preserve avisos de copyright e licença e cumpra as obrigações aplicáveis de código-fonte. Ao oferecer uma versão modificada como serviço de rede, forneça aos usuários o código-fonte correspondente.
