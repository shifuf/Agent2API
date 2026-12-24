<div align="center">

# Agent2API

**Manage AI providers, accounts and models through one gateway**

[简体中文](./docs/README.zh-CN.md) | **English** | [繁體中文](./README.zh-Hant.md) | [日本語](./README.ja.md) | [한국어](./README.ko.md) | [Português (BR)](./README.pt-BR.md)

[![license](https://img.shields.io/badge/license-AGPL--3.0-green)](./LICENSE)
[![release](https://img.shields.io/github/v/release/shifuf/Agent2API?include_prereleases)](https://github.com/shifuf/Agent2API/releases/latest)
[![server](https://img.shields.io/badge/server-Linux%20%7C%20Docker-blue)](./docs/install.en.md)
[![stars](https://img.shields.io/github/stars/shifuf/Agent2API?style=flat&color=yellow)](https://github.com/shifuf/Agent2API/stargazers)

[✨ Key Features](#-key-features) • [🚀 Quick Start](#-quick-start) • [📦 Installation & deployment](./docs/install.en.md) • [🧩 Plugin Development](./docs/plugin-development.md)

</div>

This server edition is a fork of [Agent2API](https://github.com/aimod-cc/Agent2API) licensed under AGPL-3.0-only. Administrators configure upstream services in the web panel. Applications use the gateway URL, a gateway key and a public model ID.

## ✨ Key Features

| Feature | What you can configure or inspect |
| --- | --- |
| **Routing groups** | Publish models from several providers under one ID. Try them in order, distribute traffic by weight or keep a conversation on the same account when possible. |
| **Model sync** | Fetching models for a saved channel in Model Management adds newly discovered models to the account used for the fetch. Import the models you want to make them available for routing. |
| **Protocol detection** | Enable detection per channel. If an upstream rejects the endpoint, the gateway can try a compatible protocol within the retry limit. An explicit per-model protocol takes precedence. |
| **Failover and cooldowns** | Choose which errors trigger a retry or a switch. When consecutive failures reach the threshold, the gateway skips that channel until its cooldown expires. |
| **Gateway keys** | Limit each application to specific channels, accounts, routing groups, models and usage quotas. Cloned keys inherit these limits. |
| **Request tracing and costs** | Review attempts and switches on the request timeline. Check token usage, cache hit rates and billing multipliers against request reports. |
| **Turn Guard** | Run the original xingchi-turn-guard algorithm before sending. Compact by turns or tokens, with checkpoint summaries and lightweight handoffs selected per account. |

For example, publish three channels ordered A → B → C as `team-chat`. If A is cooling down, the gateway starts with B. If B fails before sending content, the gateway can try C when the error policy, remaining retries and key permissions allow it. The application keeps requesting `team-chat`.

## 🚀 Quick start

This repository publishes tagged source code. Build `agent2api-server` or a Docker image from the tag you want. [📦 Installation & deployment](./docs/install.en.md)

| Step | Action |
| --- | --- |
| **Web panel** | Add a channel and an account, then fetch and import upstream models. |
| **Publish a model** | Create and enable a routing group. Give your application a gateway key with access to that group. |
| **Client** | Set the base URL of your OpenAI-compatible client to `<gateway-url>/v1`. Enter the gateway key and the group's public model ID. |

## 📄 License

This project uses the same [GNU Affero General Public License v3.0 (AGPL-3.0)](./LICENSE) as the provider plugin repository. Use, modification and distribution, including commercial use, are permitted under the license. Preserve copyright and license notices and fulfill applicable source-code obligations. If you offer a modified version over a network, you must offer its Corresponding Source to those users.
