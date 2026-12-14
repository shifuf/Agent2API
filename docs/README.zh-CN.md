<div align="center">

# Agent2API

**在一个网关中管理多个 AI 渠道、账号和模型**

[English](../README.md) | **简体中文** | [繁體中文](./README.zh-Hant.md) | [日本語](./README.ja.md) | [한국어](./README.ko.md) | [Português (BR)](./README.pt-BR.md)

[![license](https://img.shields.io/badge/license-AGPL--3.0-green)](../LICENSE)
[![release](https://img.shields.io/github/v/release/shifuf/Agent2API?include_prereleases)](https://github.com/shifuf/Agent2API/releases/latest)
[![server](https://img.shields.io/badge/server-Linux%20%7C%20Docker-blue)](./install.md)
[![stars](https://img.shields.io/github/stars/shifuf/Agent2API?style=flat&color=yellow)](https://github.com/shifuf/Agent2API/stargazers)

[✨ 核心特性](#-核心特性) • [💬 社区与支持](#-社区与支持) • [🚀 快速开始](#-快速开始) • [📦 安装与部署](./install.md) • [🧩 插件开发](./plugin-development.md) • [📸 界面预览与操作手册](#-界面预览与操作手册) • [🔧 开发与构建](#-开发与构建) • [📜 使用声明](#-使用声明)

</div>

本项目是 [Agent2API](https://github.com/aimod-cc/Agent2API) 的服务器定制版，沿用 AGPL-3.0-only 协议。管理员在网页面板配置上游，应用只需使用网关地址、网关 Key 和对外模型 ID。

## ✨ 核心特性

| 功能 | 在管理面板中可以做什么 |
| --- | --- |
| **路由组** | 将不同渠道的模型映射到同一个对外 ID。可按顺序切换、按权重分流，或让同一会话优先使用原账号。 |
| **模型同步** | 在「模型管理」中获取已保存渠道的模型时，新模型会合并到本次取数账号的模型列表。导入所需模型后，即可在路由组中选择。 |
| **协议自动检测** | 按渠道开启。上游拒绝当前接口时，网关可在重试次数允许的范围内尝试兼容协议。单独为模型指定的协议优先。 |
| **故障切换与冻结** | 按错误策略重试或切换渠道。连续失败达到阈值后，网关会暂时跳过该渠道，冻结到期后可再次选用。 |
| **网关 Key 权限** | 为每个应用限定可用的渠道、账号、路由组、模型和用量。克隆 Key 时会继承这些限制。 |
| **请求排查与计费** | 在请求时间线查看每次尝试和切换，结合报表核对 Token 用量、缓存命中率和计费倍率。 |

例如，将三个渠道按 A → B → C 排成路由组，对外发布为 `team-chat`。如果 A 正在冻结，网关会从 B 开始。若 B 在输出前发生可切换的错误，且重试次数和 Key 权限允许，网关会尝试 C。应用始终请求 `team-chat`。

### 其他功能

- 🔌 **统一模型接口** —— 支持 OpenAI Chat / Responses / Images 与 Anthropic Messages 协议，以及统一的模型列表；小浣熊、Loomy、ModelScope、WorkBuddy、豆包工作 提供文生图，小浣熊、Loomy、ModelScope 与 WorkBuddy 还支持参考图编辑；生图与编辑也可由 AI 助手工具调用
- 🧭 **AI 路由** —— 模型映射、账号优先级、负载均衡、会话粘性与失败切换集中配置
- 🤖 **Agent 客户端接管** —— 管理本机客户端的多套连接配置，导入现有配置、预览写入内容并切换网关或自定义服务
- 🧩 **插件扩展** —— 额外提供商独立安装和更新，地区与额度池保持隔离。原基础批包已补齐：CodeArts 对话、官方登录、托管续期与福利；CatPaw 对话、工具续接、图片输入与授权本机实时关联；豆包工作对话、异步回答、图片上传和生图、登录、本机导入、签到与任务领奖；MonkeyCode 国内及国际两地独立对话任务、工具桥、登录和每日签到。MonkeyCode 任务及本机凭据读取必须明确授权。Kiro 托管登录和显式登记后的 Cline Free 续期仍可使用；上述源码实现未做真实账号验收。
- 🧰 **网页工具模拟** —— 主程序共用适配层为明确声明的智谱清言、DeepSeek 网页与 Tabbit 模型转换工具声明、历史及结果；默认开启、可关闭，不是网页原生能力，尚未用真实账号验收。
- 🛡️ **出网代理** —— 账号与更新任务可选择代理池中的出口
- 🔑 **网关安全** —— 网关 Key 可分权、面板登录支持人机验证，未配置 Key 时默认拒绝模型请求
- 📊 **请求报表** —— 请求量、成功率、Token 消耗、缓存命中率与 365 天热力图
- ⏰ **后台维护** —— 管理模型目录刷新、凭证维护与软件更新检查；每日签到按各家自己的窗口时刻执行（Qoder 10:01、ZCode 19:01，其余跟随条目时刻），另有一轮补签只处理当天还没签上的账号；额外提供商专属任务由插件扩展
- 🖥️ **三种形态** —— 桌面端（Windows / macOS / Linux，托盘常驻）、服务端（Windows / Linux，无界面）、Docker（amd64 / arm64）；无需 Node 运行时，界面支持六种语言

## ❤️ 赞助商

感谢北辰 API、IPWO 和 ProxyLane 三家赞助商对本项目的支持。

<table>
<tr>
<td width="180" align="center"><a href="https://beichenapi.com/register?aff=QWJJYF7PT8SY"><img src="../desktop-tauri/ui/assets/providers/beichen.png" alt="北辰 API" width="64" /><br /><strong>北辰 API 中转站</strong></a></td>
<td><strong>一个接口，连接多家主流模型。</strong><br />北辰提供兼容 OpenAI 协议的 AI 接口中转服务，支持流式响应与长思考模型连接。可在 Agent2API「添加账号 → API 模板」首张卡片中选用，预填接入地址后填写自己的 API Key。<br /><br /><a href="https://beichenapi.com/register?aff=QWJJYF7PT8SY"><strong>注册 / 获取 API Key ↗</strong></a></td>
</tr>
<tr>
<td width="180" align="center"><a href="https://www.ipwo.net/?code=LQW28BAYK"><img src="../desktop-tauri/ui/assets/sponsors/ipwo.png" alt="IPWO" width="140" /><br /><strong>IPWO 家庭住宅 IP</strong></a></td>
<td><strong>动态、静态与不限量住宅代理，按需选择网络出口。</strong><br />IPWO 提供多地区住宅 IP，支持国家及城市级定位，以及 HTTP(S) / SOCKS5 协议。获取代理地址后，可在 Agent2API「网络代理」中添加，供账号与服务线路使用。<br /><br /><a href="https://www.ipwo.net/?code=LQW28BAYK"><strong>了解套餐 / 获取住宅 IP ↗</strong></a></td>
</tr>
<tr>
<td width="180" align="center"><a href="https://proxylane.dev/zh-cn/isp-proxies?utm_source=agent2api&utm_medium=partnership&utm_campaign=agent2api_202610&utm_content=github_readme"><picture><source media="(prefers-color-scheme: dark)" srcset="../assets/proxylane-logo-for-dark-bg.png" /><img src="../assets/proxylane-logo-for-light-bg.png" alt="ProxyLane" width="140" /></picture><br /><strong>ProxyLane 静态住宅 IP</strong></a></td>
<td><strong>AI 账号专用原生静态住宅 IP，独享出口不限流量。</strong><br />ProxyLane 提供静态住宅 ISP 代理：IP 来自真实家庭宽带运营商，Scamalytics 欺诈评分低，每个 IP 独享且不限流量，$3.90 起。可在 Agent2API「网络代理」页给每个账号配一个出口，首次购买使用优惠码 <code>AGENT2API25</code> 享 75 折。<br /><br /><a href="https://proxylane.dev/zh-cn/isp-proxies?utm_source=agent2api&utm_medium=partnership&utm_campaign=agent2api_202610&utm_content=github_readme"><strong>了解套餐 / 获取静态住宅 IP ↗</strong></a></td>
</tr>
</table>

## 💬 社区与支持

- **QQ 群**：Agent2API 交流群，在 QQ 里搜索群号即可加入。
  - 群 1：`1127656296`
  - 群 2：`1130894674`
  - 群 3：`1108276647`
- **Telegram 群**：<https://t.me/+9gM8YPvgRL02NGRl>
- **💖 赞赏**：如果 Agent2API 帮到了你，欢迎[请作者喝杯咖啡](./SPONSOR.md)；赞赏完全自愿，不解锁任何功能。
- **🤝 赞助 / 商务合作**：想赞助本项目，或想让你的产品出现在这里？发邮件到 [541675139@qq.com](mailto:541675139@qq.com)。

## 🚀 快速开始

本仓库按版本标签发布源码。可从对应标签构建 `agent2api-server` 或 Docker 镜像。 [📦 安装与部署](./install.md)

| 接入步骤 | 操作 |
| --- | --- |
| **管理面板** | 添加渠道和账号，获取并导入上游模型。 |
| **发布模型** | 创建并启用路由组，再为应用创建有权访问该组的网关 Key。 |
| **客户端** | 将 OpenAI 兼容客户端的 Base URL 设为 `<网关地址>/v1`，填写网关 Key 和路由组的对外 ID。 |

## 📸 界面预览与操作手册

> 按下面 6 步带标注的操作指引即可完成从装插件到接入 AI 客户端的全流程。截图自动适配 GitHub 深浅色主题；完整图文手册也内置在软件 **「文档」** 页与官网 [agent2api.dev/docs](https://agent2api.dev/docs)。

### 1. 安装插件

打开左侧 **「插件」**，按类型浏览或搜索目标服务，点击 **「安装」** 即可下载并启用：

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../desktop-tauri/ui/assets/docs/zh-CN/plugins-catalog-dark.webp" />
  <img src="../desktop-tauri/ui/assets/docs/zh-CN/plugins-catalog-light.webp" alt="插件目录：按分类浏览、搜索服务并一键安装启用" />
</picture>

### 2. 添加与管理账号

点击 **「添加账号」**，选择已安装的插件提供商完成登录，或选用内置 API 模板 / 自定义填写 Base URL 与 Key：

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../desktop-tauri/ui/assets/docs/zh-CN/accounts-add-dark.webp" />
  <img src="../desktop-tauri/ui/assets/docs/zh-CN/accounts-add-light.webp" alt="添加账号：切换插件提供商、预置 API 模板与自定义接口" />
</picture>

在账号列表中统一管理多账号池、绑定独立出网代理、随时启停并查看余额与冷却恢复时间：

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../desktop-tauri/ui/assets/docs/zh-CN/accounts-list-dark.webp" />
  <img src="../desktop-tauri/ui/assets/docs/zh-CN/accounts-list-light.webp" alt="账号管理页：多账号池、独立代理、限流冷却、有效期与余额" />
</picture>

### 3. 获取与配置模型

按提供商筛选清单、一键刷新上游模型、控制对外启停，并为不同客户端配置别名映射与协议参数：

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../desktop-tauri/ui/assets/docs/zh-CN/models-list-dark.webp" />
  <img src="../desktop-tauri/ui/assets/docs/zh-CN/models-list-light.webp" alt="模型管理页：按提供商筛选、刷新模型、启停控制与对外别名映射" />
</picture>

### 4. 路由与分组配置

创建虚拟模型分组、拖动编排提供商优先级顺序、管理会话粘滞，并在 **「请求回放」** 中核对 429 自动切号轨迹：

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../desktop-tauri/ui/assets/docs/zh-CN/routing-config-dark.webp" />
  <img src="../desktop-tauri/ui/assets/docs/zh-CN/routing-config-light.webp" alt="路由配置：新建虚拟模型分组、拖动调整提供商优先级与会话粘滞" />
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../desktop-tauri/ui/assets/docs/zh-CN/routing-replay-dark.webp" />
  <img src="../desktop-tauri/ui/assets/docs/zh-CN/routing-replay-light.webp" alt="请求回放：查看命中的路由规则、429 切号过程与最终承载账号" />
</picture>

### 5. 创建网关 API Key

按客户端或成员分配独立的网关密钥，精细控制允许访问的提供商/模型范围、最大并发以及 Token / 次数限额：

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../desktop-tauri/ui/assets/docs/zh-CN/keys-create-dark.webp" />
  <img src="../desktop-tauri/ui/assets/docs/zh-CN/keys-create-light.webp" alt="网关 API Key 配置：设置允许访问的提供商与模型范围、并发与用量上限" />
</picture>

### 6. 一键接入本机 Agent 客户端

在 **「Agent 配置」** 中选择自动检测到的客户端（Claude Code、Codex、OpenCode、VS Code Copilot 等），绑定网关 Key、勾选模型并预览差异后一键应用：

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../desktop-tauri/ui/assets/docs/zh-CN/clients-agent-dark.webp" />
  <img src="../desktop-tauri/ui/assets/docs/zh-CN/clients-agent-light.webp" alt="Agent 配置页：自动检测本机客户端、绑定网关 Key、预览应用并支持一键撤销" />
</picture>

### 报表

概览：请求数 / 成功率 / Token 总量 / Top 模型与账号、提供商排名，附用量环图与 365 天活跃热力图：

![报表概览：统计卡片、Top 账号 / 提供商、模型与提供商用量环形图](../assets/screenshots/report-overview.png)

趋势：24 小时**缓存命中率**（折线）与 **Token 消耗**（面积）双轴同图，底部按天 Token 柱状图：

![报表趋势：缓存命中率与 Token 消耗双轴趋势、按天 Token 柱状图](../assets/screenshots/report-trends.png)

## 🔧 开发与构建

### 环境要求

- Rust >= 1.77 与 Tauri 2 工具链（编译桌面端本体；Windows 上还需 WebView2 运行时）
- Node.js >= 18.17（只用于 `npm run tauri:*` 与前端构建脚本，桌面端运行时不依赖 Node）
- 目标平台：Windows / macOS / Linux 桌面端、Windows / Linux 服务端（无 GUI）、Docker 服务端

### 常用脚本

```bash
npm run tauri:install      # 安装桌面端依赖（等价 npm --prefix desktop-tauri install）
npm run tauri:dev          # 开发模式调起桌面端（自动热重载）
npm run tauri:build        # 构建桌面端安装包

npm run build:icon         # 生成图标源图（改图标设计后执行，再跑 tauri icon）
```

打包产物为 `target/release/bundle/nsis/Agent2API_<版本>_x64-setup.exe`（3.0 版约 8.6 MB；`src-tauri/.cargo/config.toml` 把 cargo 的 `target-dir` 指到了项目根的 `target/`）。

macOS 的 `.dmg` **只能在 macOS 上构建**（`npm --prefix desktop-tauri run build -- --target universal-apple-darwin`），无法从 Windows 交叉编译，所以正式产物由 CI 的 `build` 工作流产（`macos-latest` + 双目标合并）；Docker 镜像与容器内更新用的服务端包由同一工作流的 `linux-server` job 出（复用 Dockerfile 的编译路径，包内可执行文件与镜像同源同工具链）。

## 📜 使用声明

### 凭证与数据安全

账号凭证在本地数据库中加密保存，但导出文件、备份及密钥文件仍可能包含敏感数据。请妥善保管，不要上传到公开仓库、网盘或分享给他人。

### 无担保

本项目按「现状」提供，不保证可用性、稳定性、安全性或特定用途适用性。相关商标与服务的权利归各自所有者；完整许可与免责条款见 [LICENSE](../LICENSE)。

## 📄 许可

本项目与提供商插件仓库一致，采用 [GNU Affero General Public License v3.0（AGPL-3.0）](../LICENSE)。可依许可使用、修改与分发（包括商业用途），须保留版权及许可声明并履行相应源码提供义务；通过网络向用户提供修改版服务时，须向这些用户提供该版本的对应源码。

## ⭐ Star History

<a href="https://star-history.com/#aimod-cc/Agent2API&Date">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/svg?repos=aimod-cc/Agent2API&type=Date&theme=dark" />
    <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/svg?repos=aimod-cc/Agent2API&type=Date" />
    <img alt="Star History Chart" src="https://api.star-history.com/svg?repos=aimod-cc/Agent2API&type=Date" />
  </picture>
</a>

<div align="center">

**[下载最新版](https://github.com/aimod-cc/Agent2API/releases/latest)** • **[问题反馈](https://github.com/aimod-cc/Agent2API/issues)**

如果这个项目对你有帮助，欢迎点一个 ⭐️ Star！

</div>
