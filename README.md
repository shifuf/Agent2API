<div align="center">

# Agent2API

**在一个网关中管理多个 AI 渠道、账号和模型**

**简体中文** | [English](./docs/README.en.md) | [繁體中文](./docs/README.zh-Hant.md) | [日本語](./docs/README.ja.md) | [한국어](./docs/README.ko.md) | [Português (BR)](./docs/README.pt-BR.md)

[![license](https://img.shields.io/badge/license-AGPL--3.0-green)](./LICENSE)
[![release](https://img.shields.io/github/v/release/shifuf/Agent2API?include_prereleases)](https://github.com/shifuf/Agent2API/releases/latest)
[![server](https://img.shields.io/badge/server-Linux%20%7C%20Docker-blue)](./docs/install.md)
[![stars](https://img.shields.io/github/stars/shifuf/Agent2API?style=flat&color=yellow)](https://github.com/shifuf/Agent2API/stargazers)

[✨ 核心特性](#-核心特性) • [🚀 快速开始](#-快速开始) • [📦 安装与部署](./docs/install.md) • [🧩 插件开发](./docs/plugin-development.md)

</div>

本项目是 [Agent2API](https://github.com/aimod-cc/Agent2API) 的服务器定制版，沿用 AGPL-3.0-only 协议。管理员在网页面板配置上游，应用只需使用网关地址、网关 Key 和对外模型 ID。

## ✨ 核心特性

| 功能 | 在管理面板中可以做什么 |
| --- | --- |
| **路由组** | 将不同渠道的模型映射到同一个对外 ID。可按顺序切换、按权重分流，或让同一会话优先使用原账号。 |
| **模型同步** | 在「模型管理」中获取已保存渠道的模型时，新模型会合并到本次查询所用账号的模型列表。导入所需模型后，即可在路由组中选择。 |
| **协议自动检测** | 按渠道开启。上游拒绝当前接口时，网关可在重试次数允许的范围内尝试兼容协议。单独为模型指定的协议优先。 |
| **故障切换与冻结** | 按错误策略重试或切换渠道。连续失败达到阈值后，网关会暂时跳过该渠道，冻结到期后可再次选用。 |
| **网关 Key 权限** | 为每个应用限定可用的渠道、账号、路由组、模型和用量。克隆 Key 时会继承这些限制。 |
| **请求排查与计费** | 在请求时间线查看每次尝试和切换，结合报表核对 Token 用量、缓存命中率和计费倍率。 |
| **百轮守护** | 使用 xingchi-turn-guard 原始算法，在请求发出前按轮数或 token 压缩历史。支持锚点摘要和轻量交接，可按账号选择策略。 |

例如，将三个渠道按 A → B → C 排成路由组，对外发布为 `team-chat`。如果 A 正在冻结，网关会从 B 开始。若 B 在输出前发生可切换的错误，且重试次数和 Key 权限允许，网关会尝试 C。应用始终请求 `team-chat`。

## 🚀 快速开始

本仓库按版本标签发布源码。可从对应标签构建 `agent2api-server` 或 Docker 镜像。 [📦 安装与部署](./docs/install.md)

| 接入步骤 | 操作 |
| --- | --- |
| **管理面板** | 添加渠道和账号，获取并导入上游模型。 |
| **发布模型** | 创建并启用路由组，再为应用创建有权访问该组的网关 Key。 |
| **客户端** | 将 OpenAI 兼容客户端的 Base URL 设为 `<网关地址>/v1`，填写网关 Key 和路由组的对外 ID。 |

## 📄 许可

本项目沿用上游的 [GNU Affero General Public License v3.0（AGPL-3.0）](./LICENSE)。可依许可使用、修改与分发（包括商业用途），请保留版权及许可声明。通过网络提供修改版服务时，须向用户提供该版本的对应源码。
