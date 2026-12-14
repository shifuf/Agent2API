<div align="center">

# Agent2API

**在一個閘道管理多個 AI 渠道、帳號與模型**

[简体中文](../README.md) | [English](./README.en.md) | **繁體中文** | [日本語](./README.ja.md) | [한국어](./README.ko.md) | [Português (BR)](./README.pt-BR.md)

[![license](https://img.shields.io/badge/license-AGPL--3.0-green)](../LICENSE)
[![release](https://img.shields.io/github/v/release/shifuf/Agent2API?include_prereleases)](https://github.com/shifuf/Agent2API/releases/latest)
[![server](https://img.shields.io/badge/server-Linux%20%7C%20Docker-blue)](./install.zh-Hant.md)
[![stars](https://img.shields.io/github/stars/shifuf/Agent2API?style=flat&color=yellow)](https://github.com/shifuf/Agent2API/stargazers)

[✨ 核心特性](#-核心特性) • [🚀 快速開始](#-快速開始) • [📦 安裝與部署](./install.zh-Hant.md)

</div>

本專案是 [Agent2API](https://github.com/aimod-cc/Agent2API) 的伺服器客製版，沿用 AGPL-3.0-only 授權。管理員透過網頁面板設定上游服務，應用程式只需使用閘道網址、閘道 Key 和對外模型 ID。

## ✨ 核心特性

| 功能 | 管理面板中的操作 |
| --- | --- |
| **路由群組** | 將不同渠道的模型對應到同一個對外 ID。可依序切換、按權重分流，或讓同一段對話優先使用原帳號。 |
| **模型同步** | 在「模型管理」取得已儲存渠道的模型時，新模型會加入本次查詢所用帳號的模型清單。匯入所需模型後，即可在路由群組中選取。 |
| **協定自動偵測** | 各渠道可分別啟用。上游拒絕目前的端點時，閘道可在重試次數限制內嘗試相容協定。個別模型指定的協定優先。 |
| **容錯移轉與凍結** | 依錯誤處理規則重試或切換渠道。連續失敗達到門檻後，閘道會暫時略過該渠道，凍結到期後可再次選用。 |
| **閘道 Key 權限** | 為每個應用程式限定可用的渠道、帳號、路由群組、模型與用量。複製 Key 時會沿用這些限制。 |
| **請求追蹤與計費** | 在請求時間軸檢視每次嘗試與切換，搭配報表核對 Token 用量、快取命中率和計費倍率。 |
| **百輪守護** | 使用 xingchi-turn-guard 原始演算法，在請求傳送前依輪數或 token 壓縮歷史。支援錨點摘要與輕量交接，可依帳號選擇策略。 |

例如，將三個渠道依 A → B → C 排成路由群組，對外發布為 `team-chat`。若 A 正在凍結，閘道會從 B 開始。若 B 在輸出前發生可切換的錯誤，且重試次數與 Key 權限允許，閘道會嘗試 C。應用程式始終請求 `team-chat`。

## 🚀 快速開始

本儲存庫依版本標籤發布原始碼。可從對應標籤建置 `agent2api-server` 或 Docker 映像。 [📦 安裝與部署](./install.zh-Hant.md)

| 接入步驟 | 操作 |
| --- | --- |
| **管理面板** | 新增渠道與帳號，取得並匯入上游模型。 |
| **發布模型** | 建立並啟用路由群組，再為應用程式建立有權存取該群組的閘道 Key。 |
| **用戶端** | 將相容 OpenAI 的用戶端 Base URL 設為 `<閘道網址>/v1`，填入閘道 Key 與路由群組的對外 ID。 |

## 📄 授權

本專案與供應商插件倉庫一致，採用 [GNU Affero General Public License v3.0（AGPL-3.0）](../LICENSE)。可依授權使用、修改與分發（包括商業用途），須保留版權及授權聲明並履行相應原始碼提供義務；透過網路向使用者提供修改版服務時，須向這些使用者提供該版本的對應原始碼。
