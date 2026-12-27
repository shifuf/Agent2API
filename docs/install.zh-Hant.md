# 安裝與部署

本頁是三種交付形態的**完整安裝與維運說明**：桌面端（Windows / macOS / Linux）、伺服器端（Windows / Linux，無介面）、Docker。不確定該選哪個，先看下面的對照表。

各形態裝完之後**都在瀏覽器面板裡管理**（加帳號、建閘道 Key、看報表）—— 面板與閘道同連接埠，桌面端則額外有應用程式視窗。

[简体中文](./install.md) | [English](./install.en.md) | **繁體中文** | [日本語](./install.ja.md) | [한국어](./install.ko.md) | [Português (BR)](./install.pt-BR.md)

## 渠道與模型設定（本分支）

「模型管理」維護上游模型目錄，可依提供商檢視、取得、選擇及測試模型。對外模型 ID、上游關聯與選路策略統一由「路由組」管理，支援對話及圖片生成／編輯，也可使用只有一個成員的路由組。取得或啟用上游模型不會自動建立對外 ID。

帳號頁與提供商分組仍可取得上游模型；自訂渠道依 Key 群組選擇允許使用的模型。在帳號設定的憑證頁點選「檢視金鑰詳情」，可讀取、複製及隱藏已儲存憑證，不會填入替換金鑰的輸入框。手機端帳號詳情亦提供此入口。需管理員工作階段或環境變數管理 Key，普通閘道 Key 無權讀取；隱藏、切換頁面或關閉後清除顯示內容。

1. 在帳號頁點擊「新增自訂渠道」（也可從「新增帳號 → API 範本」進入），選擇 API 提供商或範本，填寫 API 位址並新增命名 Key 群組。每組可填寫多把 Key，Key 與「支援的模型」分區管理；可以先儲存尚未選擇模型的渠道，稍後再設定。依群組取得模型或點擊「取得全部群組模型」後，需選擇並確認模型；取得清單不會自動選取，未選擇模型或已停用的群組不轉發。
2. 在「路由 → 建立路由組」填寫名稱與對外模型 ID，選擇對話或圖片類型，再依提供商選擇已登入帳號取得的上游模型及參與帳號。單一模型加入一個成員即可，多渠道則加入多個成員並設定策略。對外 ID 可與上游 ID 相同；只有已儲存的路由組會佔用此名稱。成員及巢狀組必須使用相同類型。
3. 在「閘道 Key」分別建立、編輯或檢視 Key，透過清單中的「可用範圍」獨立選擇允許的渠道和對外模型；選擇面板支援搜尋、已選預覽和確認。兩項同時設定按交集生效；未選擇渠道表示全部渠道，未選擇模型表示全部已發布模型。刪除渠道會保留 Key 的原有限制。
4. 在「代理」頁管理訂閱並安裝或匯入核心。訂閱節點可用於帳號和代理池；停止核心或停用節點後，綁定的請求不會自動改成直連。

渠道使用置中表單，Key 編輯與模型選擇在旁側面板進行。候選只顯示已啟用、具有憑據且允許使用該模型的帳號。客戶端與網關 Key 僅列出啟用且有可用上游的路由組；失效的舊 Key 限制仍會保留，不會自動擴大權限。

### 升級時的路由遷移

升級前請停止容器並完整備份資料目錄，包含資料庫與帳號加密金鑰。首次啟動會將舊模型及獨立路由原子遷入路由組，保留對外 ID 大小寫、啟停狀態、帳號範圍與策略；沒有對應已發佈模型的獨立路由轉為停用草稿。原始設定保存在資料庫設定項目 `routingGroupsMigrationV1`，帳號與網關 Key 不變；重新啟動不會重複遷移。設定損壞或重名時會停止遷移並明確報錯，原設定不會被覆蓋。回退舊程式時請還原升級前的完整備份。

「路由」頁辨識廠商，提供同模型跨渠道群組建議。建議預設不發布；明確啟用自動群組，或儲存並啟用自訂群組後才對外開放。可隱藏、還原、複製、排序、匯入及匯出群組；副本和匯入群組預設停用。匯出不含帳號 ID 或本機目錄規則，匯入後請檢查渠道與帳號範圍再啟用。

策略涵蓋順序、輪詢、智慧、最少用量、消耗節奏、免費、速度、權重、手動及提供商優先。成員可指定帳號或動態納入渠道帳號，並支援巢狀群組與模型比對模式。規則支援 token 數、圖片、推理等級、用戶端、意圖、壓縮請求、時區及目錄。意圖與自動推理等級需要分類器，會增加上游呼叫；逾時或無效結果會回退一般選路。

預演可輸入請求條件，查看命中規則、首選與跳過原因，不送出請求或推進輪詢。首內容逾時僅於尚未輸出內容時切換上游；嚴格綁定不更換帳號。新群組可設定暫態錯誤等待預算，舊群組保留既有等待行為。手機端從「更多 → 路由」管理群組。停用或無可用帳號的群組不會列入用戶端與 Key 模型候選；Key 模型與渠道限制始終生效。

順序優先會先嘗試隊首，遇到可回退的失敗才繼續下一家，不會將每次請求依次分配給所有成員。上游已回傳 HTTP 200 卻遲遲沒有有效內容時，請設定「首內容逾時」（例如 20 秒）；0 表示關閉，因此可能一直等到用戶端斷線。短暫失敗等待 0 表示失敗後的 60 秒重試預算，並非每個成員的首內容期限。需要每次從隊首開始時關閉會話黏著；需要不同請求輪換成員時使用輪詢策略。內容開始輸出後不會中途換家。

## 目錄

- [選哪種形態](#選哪種形態)
- [桌面端（Windows / macOS / Linux）](#桌面端windows--macos--linux)
- [伺服器端（Windows / Linux，無介面）](#伺服器端windows--linux無介面)
- [Docker](#docker)
- [驗證與客戶端接入](#驗證與客戶端接入)
- [網路存取](#網路存取)
- [手機端](#手機端)

## 選哪種形態

依你的機器挑一行：

| 形態 | 產物 | 介面 | 說明 |
| --- | --- | --- | --- |
| **Windows 桌面端**（推薦） | `Agent2API_<版本>_x64-setup.exe` | 應用程式視窗 | NSIS 安裝包，預設裝到 `C:\Program Files\Agent2API`，安裝時需要管理員授權 |
| **macOS 桌面端** | `Agent2API_<版本>_universal.dmg` | 應用程式視窗 | 通用二進位（Apple Silicon 與 Intel 各編一遍再合併），最低 macOS 10.15 |
| **Linux 桌面端** | `Agent2API_<版本>_amd64.deb` 或 `Agent2API_<版本>_amd64.AppImage` | 應用程式視窗 | deb 裝進系統（依賴 webkit2gtk-4.1 / gtk3）；AppImage 免安裝單檔，任何發行版可用 |
| **Windows 伺服器端**（無 GUI） | `agent2api-server-windows-amd64.zip` | **瀏覽器面板** | 命令列安裝、註冊成 Windows 服務，見 [伺服器端](#伺服器端windows--linux無介面) |
| **Linux 伺服器端**（無 GUI） | `agent2api-server-linux-<arch>.tar.gz` | **瀏覽器面板** | 命令列安裝、systemd 代管；同一個包也是容器內更新載荷 |
| **Docker** | `ghcr.io/shifuf/agent2api:latest` | **瀏覽器面板** | amd64 / arm64 雙架構，見 [Docker 部署](#docker) |

> 選哪個：**自己有桌面**（要系統匣、開機自動啟動、本機登入狀態匯入）→ 桌面端；
> **伺服器上沒有圖形介面**（Windows Server / Linux 伺服器）→ 伺服器端包；
> **已經跑 Docker** → 映像檔。
>
> 桌面端需要圖形介面，**裝不到無 GUI 的伺服器上**。伺服器端包不連結任何
> WebView / GTK 依賴，一個執行檔加一個 `ui/` 目錄就能跑。

## 桌面端（Windows / macOS / Linux）

**桌面端**（Windows / macOS / Linux）安裝後啟動即可，**無需安裝 Node 或任何其它執行環境**；閘道跑在應用程式行程內，常駐系統匣。

1. 首次啟動即在應用程式行程內啟動本機閘道（連接埠 3065）並開啟主視窗；若偵測到舊版本的資料目錄或資料檔案，會彈窗提示遷移，依指引操作即可。
2. 點「帳號」頁的「新增帳號」，選供應商後依彈窗提示完成登入或填寫憑證即可（方式以彈窗為準：網頁登入 / 手機驗證碼 / 貼上憑證 / 匯入本機登入狀態）。
3. 把 OpenAI 客戶端的 `base_url` 填成 `http://127.0.0.1:3065/v1`，`api_key` 隨便填（例如 `sk-local`，未啟用鑑權時伺服器端不校驗）。

關閉視窗預設最小化到系統匣，閘道繼續在背景轉發；徹底結束請在系統匣圖示按右鍵選「結束」。

> **macOS 首次開啟**：dmg 裡的應用程式未做 Apple 程式碼簽章與公證（簽章需要付費的 Apple Developer 帳號，見 `.github/workflows/build.yml` 的說明），Gatekeeper 會攔下首次啟動 —— 到「系統設定 → 隱私權與安全性」手動放行一次即可。
>
> **Linux 桌面端**：系統匣依賴 `libayatana-appindicator3`（多數桌面環境已內建）；若圖示不顯示，裝 `libayatana-appindicator3-1` 後重開即可。AppImage 首次執行前需要可執行位（`chmod +x`，程式在「開啟安裝包」時會自動補）。更新方式：deb 走系統安裝器（安裝時會問一次密碼），AppImage 是換檔案即升級。
>
> **桌面端的差異**：AutoClaw 與智譜清言的「匯入本機登入狀態」只在 Windows 可用（讀的是 Windows 的 DPAPI 密文，macOS / Linux 上整段收起）；其餘家（小浣熊 / CatPaw / Cline）讀的是 `HOME` 下的明文檔案，三個平台都可用。系統匣、開機自動啟動、網路存取與網頁面板代管在 macOS / Linux 上同樣支援。

## 伺服器端（Windows / Linux，無介面）

給**沒有圖形介面的伺服器**用（Windows Server、Linux 伺服器、雲端主機）。產物是同一份
`agent2api-server` 二進位檔：無視窗、無系統匣、不連結 WebView / GTK，執行時不依賴
Node 或任何其它執行環境。指令只負責**安裝**，裝完之後的管理（加帳號、建 Key、
看報表）都在瀏覽器面板裡做。

服務以系統服務方式常駐：開機自動啟動、崩潰自動拉起、無主控台在背景下執行。

### Windows Server

下載 `agent2api-server-windows-amd64.zip`，解壓後**以系統管理員身分**開啟 PowerShell：

```powershell
Expand-Archive agent2api-server-windows-amd64.zip -DestinationPath C:\agent2api-pkg
cd C:\agent2api-pkg
.\install-service.ps1
```

腳本會：把程式裝到 `C:\Agent2API`、資料落到 `C:\ProgramData\Agent2API`、註冊名為
`Agent2API` 的 Windows 服務（`LocalSystem`，開機自動啟動）、加入防火牆輸入規則，然後啟動。

```powershell
# 自訂位置與連接埠
.\install-service.ps1 -InstallDir D:\apps\agent2api -DataDir D:\data\agent2api -Port 8080

# 日常管理
Get-Service Agent2API
Restart-Service Agent2API
Stop-Service Agent2API

# 解除安裝（保留資料）；加 -Purge 連程式與資料一起刪
.\install-service.ps1 -Uninstall
```

**一鍵更新**：標準 Windows 服務安裝可在「設定 → 更新」點擊「一鍵更新」。確認後自動下載 Windows x64 伺服器套件，獨立驗證官方摘要，由臨時升級程序停止服務、等待檔案占用釋放、備份替換並重新啟動。確認新版服務執行後頁面自動重新整理；帳號、設定和資料不刪除。

**舊安裝接入 / 手動升級**：把新版伺服器套件解壓縮到新的目錄，以管理員身分執行一次 `install-service.ps1`。腳本預設保留已登記的安裝目錄、資料目錄、連接埠、環境設定和服務帳號；只有明確傳入的連接埠等選項才覆蓋原值，目錄遷移需單獨進行。此次接入完成後可使用面板一鍵更新。

程式目錄僅系統和管理員可寫，升級工作目錄為 `<安裝目錄>\.service-update`，不新增常駐服務。`AGENT2API_WINDOWS_UPDATE=0` 可在服務環境變數中關閉入口。自訂服務帳號、目錄連結、網路路徑及受外部處理程序群組託管的部署保留手動升級，不自動提升權限。替換失敗會恢復舊檔案；新版啟動未確認時保留升級日誌與備份，不自動回退資料庫。

> **兩個 Windows 特有的坑，腳本已經處理好了**：
> 服務行程的工作目錄是 `C:\Windows\system32` 而不是 exe 所在目錄 —— 介面目錄靠
> exe 路徑定位，不受影響；資料目錄則由腳本明確寫入服務登錄檔的
> `AGENT2API_PROXY_HOME`（不設的話會落到 LocalSystem 的
> `C:\Windows\system32\config\systemprofile` 下，幾乎不可能找到）。
> 服務沒有主控台，所以日誌同時落檔案 `C:\ProgramData\Agent2API\logs\server.log`。

### Linux（systemd）

```bash
tar -xzf agent2api-server-linux-amd64.tar.gz
cd agent2api-server-linux-amd64      # 或解包後的目錄名
sudo bash install.sh
```

腳本會：預設以**目前登入帳號**執行（不新建不可登入系統帳號；透過 `sudo` 執行自動取目前登入使用者，直接 `root` 登入則取 `root`；也可用 `sudo bash install.sh --user <使用者名稱>` 指定其他已存在的登入帳號），裝程式到 `/opt/agent2api`、資料落 `/var/lib/agent2api`、設定寫到 `/etc/agent2api/agent2api.env`、裝 systemd 單元並 `enable + start`。

服務僅放行資料目錄與該使用者主目錄的讀寫權限（程式目錄、系統目錄與其他使用者主目錄仍維持唯讀保護），裝完即支援**遠端切換用戶端帳號、遠端設定伺服器用戶端、安裝 MCP/Skill 與伺服器直連用量採集**。如需完全隔離部署，建議使用 Docker。

```bash
# 升級（保留資料與設定，舊二進位檔備份為 .bak；舊版隔離模式安裝會自動無損遷移至目前登入帳號）
sudo bash install.sh --upgrade

# 解除安裝（保留資料）；加 --purge 連資料與設定一起刪（絕不刪除個人登入帳號）
sudo bash install.sh --uninstall

# 日常管理
systemctl status agent2api
systemctl restart agent2api
journalctl -u agent2api -f
```

開機自動啟動、崩潰自動拉起（`Restart=always`）、SIGTERM 優雅停機（等在途請求跑完
再結束，SSE 長連線不會被打斷）都已配好。設定改 `/etc/agent2api/agent2api.env`
後 `systemctl restart agent2api` 生效。

> **systemd 一鍵更新**：標準安裝均包含受限升級程式，在面板點擊「一鍵更新」並確認後，會下載、獨立驗證官方校驗值、備份替換、重新啟動並確認新版服務。服務執行帳號、帳號資料與設定均保持不變，程式目錄始終由 root 保護。
>
> 早期以隔離帳號 `agent2api` 安裝的機器，面板仍可正常一鍵更新；若需自動遷移至目前登入帳號以解鎖遠端用戶端功能，下載新版伺服器套件後在解壓目錄執行一次 `sudo bash install.sh --upgrade` 即可（保留全部帳號與設定）。非官方受管的自訂服務帳號或安裝路徑不會被腳本強制改寫，繼續使用原部署方式升級。`AGENT2API_SYSTEMD_UPDATE=0` 可關閉面板入口；停用 `agent2api-updater.socket` 可停用升級元件。`AGENT2API_SELF_UPDATE` 仍為 Docker 專用，不要在裸機開啟。
>
> 更新元件透過本機 socket 運作，不開放網路連接埠。發布策略與校驗資訊只從官網取得；獨立驗證需要代理時，可在 `/etc/agent2api/updater.env` 設定 `HTTPS_PROXY`。替換失敗會還原；新版啟動未確認成功時保留 `/opt/agent2api/.before-update-*` 恢復檔案並報告失敗，不自動回退資料庫。

### 裝完之後

`/` 是公開首頁。`/shifufadmin` 是網頁管理面板唯一的登入入口。若設定了 `AGENT2API_PANEL_PORT`，請使用該面板連接埠開啟下列網址。

```
http://<伺服器IP>:3065/shifufadmin
```

1. 已有管理員時用帳號密碼登入。尚無管理員但已設定閘道 Key 時，預設顯示 Key 表單，瀏覽器接受有效且無權限限制的 Key。管理員與 Key 均未設定時，一般驗證模式會顯示註冊表單。若此時設定了 `AGENT2API_ALLOW_NO_KEY=1`，`/shifufadmin` 會直接開啟管理介面，仍可透過 `/shifufadmin?setup=1` 註冊管理員。
2. 登入後在「閘道 Key」頁建立用戶端所需的 API Key，或使用已設定的 Key
3. 客戶端 `base_url` 填 `http://<伺服器IP>:3065/v1`，`api_key` 填選用的閘道 Key

管理員尚未建立時，包含重設管理員後，可點擊註冊連結或直接開啟 `/shifufadmin?setup=1` 進入註冊表單。公開的 `POST /api/panel/setup` 依既有註冊規則處理，無需先驗證閘道 Key。

> ⚠️ **建 Key 之前 `/v1/*` 會拒絕服務**（fail-closed）。這是刻意的：伺服器端形態
> 綁 `0.0.0.0`，沒配 Key 就把上游額度對全網開放是不可接受的。

### 無人值守部署

管理員和閘道 Key 都能用環境變數預置，跳過瀏覽器裡的手動步驟：

| 變數 | 說明 |
| --- | --- |
| `AGENT2API_ADMIN_USER` + `AGENT2API_ADMIN_PASSWORD` | 預置管理員（密碼明文填，啟動時自動轉 bcrypt）；也可用 `AGENT2API_ADMIN_PASSWORD_HASH` 直接給雜湊 |
| `AGENT2API_PROXY_API_KEY` | 預置一把閘道 Key，跳過「面板裡建第一把」。尚無管理員時預設顯示 Key 登入表單 |
| `AGENT2API_PROXY_HOME` | 資料目錄 |
| `AGENT2API_HOST` / `AGENT2API_PROXY_PORT` | 監聽位址（預設 `0.0.0.0`）/ 連接埠（預設 `3065`） |
| `AGENT2API_TLS_CERT` / `AGENT2API_TLS_KEY` | PEM 憑證鏈和未加密私密金鑰路徑。同時設定後，閘道和面板都使用 HTTPS，連接埠不變。兩者皆空時使用 HTTP，缺一項或載入失敗時拒絕啟動。 |
| `AGENT2API_TRUSTED_PROXIES` | 可信反向代理 IP/CIDR 白名單（逗號分隔，如 `127.0.0.1/32,10.0.0.0/8`）。預設留空不信任轉發標頭；僅直連對端命中白名單時從 `X-Forwarded-For` 由右向左解析真實用戶端 IP |
| `AGENT2API_GATEWAY_MAX_BODY_BYTES` | 推論請求本文上限（正整數位元組數，預設無限制）。超限時回傳 HTTP 413。 |
| `AGENT2API_PANEL_PORT` | 面板分連接埠：管理面單獨監聽該連接埠，主連接埠只留 `/v1/*` |
| `AGENT2API_ALLOW_NO_KEY` | 設 `1` 關閉 fail-closed（僅純內網） |
| `AGENT2API_LOG_FILE` | 日誌檔路徑，預設 `{資料目錄}/logs/server.log` |
| `AGENT2API_VERBOSE` | 設 `1` 開啟 debug 日誌 |
| `AGENT2API_BUN_PATH` | 指定本機 Bun 執行檔絕對路徑（需 1.2.0+），用於執行第三方相容腳本外掛，優先級高於介面設定 |
| `AGENT2API_AGY_MAX_POOLED_PROCS` | Antigravity `agy acp` 閒置行程池上限（預設 `4`，範圍 0~64；設為 `0` 時閒置行程用完即關） |
| `AGENT2API_AGY_IDLE_TTL_SECS` | Antigravity `agy acp` 閒置行程逾時回收時間（秒，預設 `180`，範圍 10~3600） |

**HTTPS**

- 啟用後原連接埠只接受 HTTPS，HTTP 請求會中斷，不會自動重新導向。請把瀏覽器書籤、AI 用戶端和手機 App 的網址從 `http://` 改成 `https://`。本機 Agent 使用 `https://127.0.0.1` 時，用戶端必須信任憑證，且憑證須涵蓋該 IP。
- 伺服器每 30 秒檢查檔案，Unix 也可傳送 `SIGHUP` 立即檢查。新憑證和私密金鑰相符後才用於新連線。更新失敗時保留舊憑證並重試，不影響現有連線。Docker 請以唯讀方式掛載整個憑證目錄（例如 `./certs:/tls:ro`），讓容器能看見續期時替換的檔案。
- 在 Linux 上，`install.sh` 預設使用目前登入帳號執行 systemd 服務。若該帳號無法讀取 Certbot 的 `/etc/letsencrypt/live` 或 `archive` 目錄，請在續期後將憑證鏈和私密金鑰部署到服務帳號可讀的專用目錄（如 `/etc/agent2api/tls`），並限制私密金鑰的讀取權限。只有啟用 HTTPS 才會處理 `SIGHUP`，HTTP 模式下傳送此訊號預設會終止程序。

Linux 寫在 `/etc/agent2api/agent2api.env`；Windows 改服務登錄檔的
`HKLM\SYSTEM\CurrentControlSet\Services\Agent2API\Environment`（`install-service.ps1`
已經寫好基礎項，重跑時保留既有設定，只依明確傳入的參數修改對應項目）。

> **帳號無法預置**：帳號需要掃碼 / 驗證碼 / 貼上憑證，這一步由上游協定決定，
> 繞不過去。批量部署可以把已經配好的**資料目錄整個拷過去**（SQLite 庫 +
> `account.key` 在同一個目錄裡），帳號隨之遷移。

**Trae 回答完整性檢查（桌面端 / 伺服器端 / Docker）**：預設開啟。僅在排查相容性誤判時，才為閘道行程設定 `AGENT2API_TRAE_NO_REQUIRE_TERMINAL=1`（也接受 `true` / `yes` / `on`），再重新啟動閘道，讓外掛繼承新環境。關閉後可能再次把缺少上游結束訊號的半截回答視為成功；移除該變數並重新啟動即可恢復檢查。此開關需要包含此修復的「提供商增強」外掛。

## Docker

本儲存庫已移除 GitHub Actions 工作流程。請在目標版本的原始碼根目錄建置映像。使用 `ghcr.io/shifuf/agent2api` 時，請先核對已發布標籤對應的版本。

```bash
docker build -t agent2api:local .
```

本儲存庫的 Compose 檔案支援 `AGENT2API_IMAGE`（預設 `ghcr.io/shifuf/agent2api`）與 `AGENT2API_VERSION`（預設 `latest`）；兩項僅用於選擇映像，不傳入應用程式。拉取並部署：

```bash
docker compose up -d --pull always --no-build
AGENT2API_VERSION=beta docker compose up -d --pull always --no-build
```

```bash
docker run -d --name agent2api --restart unless-stopped \
  -p 3065:3065 -v ./data:/data \
  ghcr.io/shifuf/agent2api:latest
```

瀏覽器開啟 `http://<主機>:3065/shifufadmin`，依上文的管理員、Key 或註冊模式進入。登入後在「閘道 Key」頁管理用戶端 Key。`http://<主機>:3065/v1` 是 OpenAI 相容端點（未建立 Key 前拒絕轉發）。所有狀態（SQLite 資料庫 / 設定 / 日誌）都落在 `./data` 一個卷裡。

compose 使用者（amd64 / arm64 都有映像）：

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

環境變數（都可選）：

| 變數 | 說明 |
| --- | --- |
| `AGENT2API_ADMIN_USER` + `AGENT2API_ADMIN_PASSWORD` | 預置管理員帳號密碼（密碼明文填，啟動時自動轉雜湊）。尚無管理員時可經註冊連結或 `/shifufadmin?setup=1` 註冊 |
| `AGENT2API_PANEL_PORT` | 面板分連接埠：設定後面板（介面 + `/api/*`）單獨監聽該連接埠，公網只映射主連接埠即可把管理面留在內網（面板連接埠綁定迴環位址，寫 `127.0.0.1:3066:3066`） |
| `AGENT2API_HOST` / `AGENT2API_PROXY_PORT` | 監聽位址（預設 `0.0.0.0`）/ 連接埠（預設 `3065`） |
| `AGENT2API_TLS_CERT` / `AGENT2API_TLS_KEY` | PEM 憑證鏈和未加密私密金鑰路徑。同時設定後，閘道和面板都使用 HTTPS，連接埠不變。兩者皆空時使用 HTTP，缺一項或載入失敗時拒絕啟動。 |
| `AGENT2API_TRUSTED_PROXIES` | 可信反向代理 IP/CIDR 白名單（逗號分隔，如 `127.0.0.1/32,10.0.0.0/8`）。預設留空不信任轉發標頭；僅直連對端命中白名單時從 `X-Forwarded-For` 由右向左解析真實用戶端 IP |
| `AGENT2API_GATEWAY_MAX_BODY_BYTES` | 推論請求本文上限（正整數位元組數，預設無限制）。超限時回傳 HTTP 413。 |
| `AGENT2API_ALLOW_NO_KEY` | 設 `1` 關閉 fail-closed（未設 Key 也放行 `/v1`，僅限純內網） |
| `AGENT2API_CAPTCHA_ENABLED` | 登入頁人機驗證元件：預設 `1` 開啟，`0` 關閉 |
| `TZ` | 容器进程時區（預設 `Asia/Shanghai`）：報表／請求日誌按天切分、帳號預熱、積分日報、Key 用量與限速視窗、日誌保留都跟隨它。非中國區請明確設為 `UTC` 等；改動會平移這些按天邊界（升級時屬行為變更） |
| `AGENT2API_SELF_UPDATE` | 容器內的更新入口：此 fork 預設 `0` 關閉，使用 Compose 拉取自己的映像升級；明確設為 `1` 前應將更新來源設為自己的 Release |
| `AGENT2API_IMAGE_CACHE_MB` | 生成圖片的下載記憶體快取上限（MiB，預設 `128`，範圍 8~4096）。寫壞 / 越界回落預設值 |
| `AGENT2API_IMAGE_COMPRESS_CACHE_MB` | 工作階段圖片壓縮結果的記憶體快取上限（MiB，預設 `128`，範圍 8~4096，口徑同上） |
| `AGENT2API_AGY_MAX_POOLED_PROCS` | Antigravity `agy acp` 閒置行程池上限（預設 `4`，範圍 0~64；設為 `0` 時閒置行程用完即關） |
| `AGENT2API_AGY_IDLE_TTL_SECS` | Antigravity `agy acp` 閒置行程逾時回收時間（秒，預設 `180`，範圍 10~3600） |

映像與儲存庫 Compose 檔案預設使用 `TZ=Asia/Shanghai`，可透過 Compose 的 `.env` 檔案或 `docker run -e TZ=UTC` 覆寫。Linux 上若需跟隨宿主時區，可唯讀掛載 `/etc/localtime:/etc/localtime:ro`，並設定 `TZ=:/etc/localtime`。明確命名的 `TZ` 優先於該掛載。升級時保持原有時區，可保持報表與日誌的每日邊界。

軟體與外掛更新只透過 [Agent2API 官網](https://agent2api.dev/downloads) 檢查版本和下載安裝套件，不再支援自訂更新來源或 GitHub 加速來源，也不需要 GitHub 權杖。連線官網的對外代理仍可在「更新設定」中選擇。

從原始碼建置：複製本儲存庫後執行 `docker compose up -d --build --pull never`。Dockerfile 依 lock 檔安裝相依套件並重建前端，最終映像只包含閘道和面板，不含 Node / Rust 工具鏈。

### 從上游容器遷移到此 fork

請先確認可拉取目標映像，或依本機建置的映像調整下方指令。以下假設 Linux 上有以 `docker run` 建立的 `agent2api`、連接埠 `3065:3065`、`AGENT2API_PROXY_HOME=/data`，以及 bind mount `/www/server/panel/data:/data`。路徑僅為範例，先核對實際掛載，不可從目前目錄推測原本的 `./data`：

```bash
docker inspect --format '{{.Config.Image}}{{println}}{{range .Mounts}}{{println .Type .Source "->" .Destination}}{{end}}' agent2api
```

保留整個資料目錄，包括 `agent2api.db`、可能存在的 `-wal` / `-shm`、`account.key`、`update-token.key`、`cloud-sync.key`、外掛及舊設定。若舊容器設有 `AGENT2API_ACCOUNT_KEY`，必須保留原值；有效環境金鑰優先於 `account.key`，不可重新產生替代金鑰。下方僅將此環境變數存入受保護的檔案，不在終端顯示。其他自訂環境變數、連接埠、網路及額外掛載也要沿用。

新版使用獨立目錄中的副本，原目錄留給舊容器。`/www/server/panel/data` 可能同時屬於伺服器面板，不可整體移動、覆寫或清空。副本與備份可能包含其他檔案，請將遷移目錄和金鑰檔案當作敏感備份保管。在伺服器的 **root Bash** 執行並替換映像佔位符；先拉取映像，再停止舊容器、複製及打包，任一步驟失敗即停止。請預留副本與封存檔的空間；停機時間包含複製、備份和新版啟動時間。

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

保存最後輸出的 `migration_dir`。若複製或打包失敗，舊容器尚未改名，可執行 `docker start agent2api` 恢復服務，再處理備份問題；不要繼續替換命令。保留舊容器也會保留可寫層：若曾透過面板原地更新，這比重新拉取舊映像標籤更能準確還原原程式。

啟動後檢查 `/health`，並在面板核對帳號、憑證狀態、閘道 Key、外掛及路由組。帳號與 Key 保留，既有手動對外模型依上文遷入路由組。上游目錄僅管理來源，不會自動發布模型。請在「路由」檢查遷移結果，依需求建立並啟用路由組、沿用客戶端原模型 ID，再用原 Key 驗證實際請求。健康檢查通過不代表業務已恢復。後續升級仍掛載輸出目錄內的 `data`，並維持 `AGENT2API_SELF_UPDATE=0`。

回復舊版時，將遷移目錄替換為剛才記錄的路徑。先停止新版，再啟動保留的舊容器；舊容器仍使用未被新版升級的原目錄，因此不必覆寫任何資料庫：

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

保留舊容器、原資料目錄、`data-before-fork.tar` 和 `account-key.env`，不要同時執行新舊實例。若選擇在原目錄就地升級，回復時必須還原升級前的完整資料及原金鑰，不能只換舊映像：例如 `3.3.0-beta.5/.6` 的 schema 22 會升為 `3.4.2` 的 schema 24，舊程式拒絕開啟較新版資料庫。Compose 部署也應先停止服務、備份並複製到獨立目錄，再修改映像、資料掛載及 `AGENT2API_SELF_UPDATE`，並保留原 Compose 設定供回復。

### 記憶體佔用

映像裡的閘道（Linux 目標）已內建 jemalloc 記憶體配置器。長時間執行、多帳號並行轉發時，它比系統內建的配置器更不容易產生記憶體碎片、RSS 也不容易緩慢成長 —— 這正是小記憶體機器最常被拖垮或 OOM 的一環。

小記憶體機器建議給容器設一個記憶體上限：超限時核心會終止行程，再由 `restart: unless-stopped` 拉起，表現為「重啟一次」，而不是把主機（或同機其它服務）拖垮。

```bash
# docker run
docker run -d --name agent2api --restart unless-stopped --memory=1g \
  -p 3065:3065 -v ./data:/data \
  ghcr.io/shifuf/agent2api:latest
```

compose 使用者在服務裡加一行 `mem_limit: 1g`（`docker-compose.yml` 已附註解示例）；swarm 或 `docker compose --compatibility` 用 `deploy.resources.limits.memory`。1g 只是起點，依實際併發量調整。

兩處常駐記憶體的圖片快取上限都能用環境變數調小（預設各 `128` MiB）：`AGENT2API_IMAGE_CACHE_MB`（生成圖片的下載快取）、`AGENT2API_IMAGE_COMPRESS_CACHE_MB`（工作階段圖片壓縮結果快取）。寫壞或越界會回落預設值，不會讓服務起不來。

`MALLOC_ARENA_MAX=2` 這類 glibc 配置器調校，只對**沒有內建 jemalloc 的形態**有意義（舊版映像、自行編譯的伺服器端、桌面端）；本映像已不需要設定它。

**網頁面板的功能差異**（源於「沒有本機桌面客戶端」）：網頁登入（WorkBuddy / Qoder / Cline）、手機驗證碼、貼上憑證完全可用；需要本機回呼的網頁登入（AutoClaw / CatPaw / Accio / CodeArts / Trae）與「匯入本機登入狀態」不可用，請改用貼上憑證。桌面端開著「同時開放網頁管理面板」時，用瀏覽器存取該面板也是這一套差異 —— 同一份介面、同一套判定。

### 容器內更新（選用）

此 fork 預設設定 `AGENT2API_SELF_UPDATE=0`，透過 `docker compose up -d --pull always --no-build` 更新容器並保留 `./data`。映像標籤與執行程式碼因此保持一致，也避免將自行維護的功能替換成上游 Release。

若需要容器內原地更新，可明確設定 `AGENT2API_SELF_UPDATE=1`，並將 `WORKBUDDY_UPDATE_REPO` / `WORKBUDDY_UPDATE_API_BASE` 指向自行維護的發布來源。面板會下載 `agent2api-server-linux-<arch>.tar.gz` 並驗證 `.sha256`，替換執行檔與 `ui/`，再由 restart 策略啟動新行程。

同一個 `agent2api-server-linux-<arch>.tar.gz` 也是 [Linux 伺服器端](#linuxsystemd) 的安裝包：包內的 `agent2api-server` 與 `ui/` 是這條更新鏈按名取得的項目，另外還帶著 `install.sh` / `agent2api.service` / `agent2api.env.example`。容器更新鏈只認前兩個項目（其餘讀完即丟，見 `selfupdate::extract_bundle`），所以一份產物同時服務兩種用途 —— 容器裡解包替換，裸機上解包跑 `install.sh`。

代價要清楚：更新後容器標籤與**實際執行的版本會漂移**（`docker inspect` 顯示的仍是舊 tag），執行 `docker compose pull && up -d` 重建容器會回到映像裡的版本。想固定版本就別開這個入口。

## 驗證與客戶端接入

閘道起來後，用 curl 確認連線性（`model` 填 `GET /v1/models` 裡任一實際存在的名字）：

```bash
curl http://127.0.0.1:3065/health
curl http://127.0.0.1:3065/v1/models

curl http://127.0.0.1:3065/v1/chat/completions \
  -H 'Content-Type: application/json' \
  -d '{"model":"deepseek-v4.1-flash","messages":[{"role":"user","content":"你好"}],"stream":true}'
```

客戶端接入範例（Python SDK）：

```python
from openai import OpenAI

client = OpenAI(base_url="http://127.0.0.1:3065/v1", api_key="sk-local")
resp = client.chat.completions.create(
    model="deepseek-v4.1-flash",     # 清單裡有哪家就是哪家，見 GET /v1/models
    messages=[{"role": "user", "content": "你好"}],
)
print(resp.choices[0].message.content)
```

**瀏覽器裡的頁面**（自建 Web UI 等）用 `fetch` 直連會被跨來源預檢拒絕——閘道預設不回應 CORS，預檢落到 API Key 校驗上得 401。兩種解法：① 設定頁「安全 → 閘道跨來源存取」開啟（來源 `*`；此時任何網頁都能借本機閘道打上游，建議同時設定「閘道 Key」）；② 頁面與閘道同來源——本地靜態服務託管頁面並把 `/v1` 反向代理到 `127.0.0.1:3065`。

<a id="區域網路存取"></a>

## 網路存取

桌面端預設只監聽 `127.0.0.1`。在「設定 → 閘道 → 網路存取」開啟「允許其他裝置存取閘道」後，改為監聽所有 IPv4 網路介面卡（`0.0.0.0`）。**這不是僅限區域網路的限制，也不會自動開放到公網**；實際存取範圍取決於網路路由、連接埠轉送與防火牆。介面分開顯示本機 API 位址和網頁管理位址，連線時使用目標裝置可達的位址，顯示本機位址不代表公網可達。開啟前必須註冊面板管理員：管理介面要求管理員工作階段或閘道 Key，API 呼叫需要已啟用的閘道 Key，沒有時自動建立一把「預設」Key。「同時開放網頁管理面板」預設關閉。修改任一開關都需要重新啟動應用程式。

桌面安裝包含有網頁面板資源 `ui/`。開啟「同時開放網頁管理面板」後，能連線到閘道的裝置可用瀏覽器登入管理，存取範圍與閘道相同；關閉此項只停止提供網頁介面，不影響 API 轉發與本機桌面管理。**桌面視窗使用獨立的本機工作階段，不需要額外網頁登入**；瀏覽器存取面板時需要管理員帳號登入。

### 反向代理（Nginx）

若透過 Nginx 開放面板或閘道，除了調大 `proxy_read_timeout` 之外，還需注意：

- **面板即時推送（`/api/panel/events`）必須關閉緩衝與 gzip 壓縮**：伺服器每 15 秒發送一次心跳，並已附上 `X-Accel-Buffering: no` 與 `Cache-Control: no-cache, no-store, no-transform`，但若 Nginx 啟用了 `gzip on`（或前置 CDN / 反向代理啟用了回應緩衝與壓縮），小塊事件串流仍會被滯留在緩衝區中，導致前端逾時反覆重連。
- **保持 `/health` 原樣轉發**：面板會定期偵測 `/health` 回傳的 JSON 狀態；若反向代理攔截、改寫或未轉發 `/health`，頂部會反覆提示「未連上伺服器」。拆連接埠部署（設定 `AGENT2API_PANEL_PORT`）時，面板連接埠同樣提供 `/health`（`3.6.3` 及更早版本未在面板連接埠掛載此路徑，需在面板反向代理中將 `location = /health` 單獨轉發至閘道連接埠）。
- **透傳真實用戶端 IP（按需開啟）**：閘道預設只讀取直連對端 IP，絕不預設信任 `X-Forwarded-For` 等請求標頭以防偽造；經同機或內網 Nginx 反向代理時，可為閘道行程設定 `AGENT2API_TRUSTED_PROXIES`（例如同機填 `127.0.0.1/32`，容器橋接依實際代理 IP/CIDR 填寫，多層代理依白名單由右向左剝離，不單獨讀取 `X-Real-IP`）。僅將確認受控的反向代理位址加入白名單。

參考設定：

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

# 面板 SSE 即時推送：關閉緩衝與 gzip，避免心跳被滯留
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

> 若 Nginx 前方還有 CDN、WAF 或多層反向代理，同樣需要為 `/api/panel/events`（以及 `/v1/` 串流介面）關閉緩衝與壓縮。

## 手機端

手機端有三種形態，按需要選：

| 形態 | 怎麼裝 | 適合 |
| --- | --- | --- |
| **瀏覽器 / PWA** | 手機瀏覽器開啟 `/m`，可「加入主畫面」 | 臨時看、不想裝東西、iPhone 首選 |
| **Android APK** | 從[官網下載頁](https://agent2api.dev/downloads)或 Release 裝 `Agent2API-<版本>.apk` | 要圖示、要全螢幕、要管多台伺服器 |
| **iOS IPA** | 從[官網下載頁](https://agent2api.dev/downloads)或 Release 裝 `Agent2API-<版本>.ipa`（未簽名，需自行重簽） | 要圖示、要全螢幕 |

三者的介面是同一份程式碼，差別在「誰提供頁面」：PWA 由閘道提供（所以必須開「同時開放網頁管理面板」），APK / IPA 把介面打進包裡（所以離線也能起介面，且不需要那個開關）。

### 前置條件（按形態）

**桌面端（Windows / macOS / Linux）**：先開啟網路存取；瀏覽器 / PWA 還需開啟網頁管理面板。

1. 「設定 → 閘道 → 網路存取 → 允許其他裝置存取閘道」—— 允許其他裝置連線到閘道，實際範圍取決於網路與防火牆。開啟前需註冊面板管理員，沒有已啟用的閘道 Key 時自動建立一把「預設」Key。
2. 「設定 → 閘道 → 網路存取 → 同時開放網頁管理面板」—— 託管 `ui/` 靜態目錄。**瀏覽器 / PWA 形態需要它**（`/m` 由閘道提供，開關關著時 404）；**APK / IPA 不需要**（介面在包裡），但仍然要第 1 項，否則閘道只監聽 `127.0.0.1`，手機連不上。

兩項都要重新啟動後生效。

**伺服器端 / Docker**：不用額外開開關 —— 這兩種形態預設就監聽所有網路介面卡、預設託管 `ui/`（Dockerfile 裡 `AGENT2API_UI_DIR=/app/ui` 是寫死的）。只要容器或服務的埠對區域網路可達即可。若你手動設過 `AGENT2API_HOST=127.0.0.1`，改成 `0.0.0.0`；若 `AGENT2API_UI_DIR` 指向的目錄不存在，面板會 404 而 API 照常工作。

### 在手機上開啟（瀏覽器 / PWA）

`http://<閘道所在機器的區域網路 IP>:3065/m`

桌面端就是上一步介面給出的那個位址（形如 `192.168.1.23`），把埠後面的 `/v1` 換成 `/m`。Docker / 伺服器端用主機的區域網路 IP 與對應的埠。

需要驗證時，未登入會跳到 `/shifufadmin?next=%2Fm`，登入後自動回到手機端。已有管理員時用密碼登入。尚無管理員但已設定 Key 時預設顯示 Key 表單，接受有效且無權限限制的 Key，兩者均無時一般驗證模式顯示註冊表單。若兩者均未設定且設定了 `AGENT2API_ALLOW_NO_KEY=1`，`/m` 會直接開啟行動管理頁。需要建立管理員時可點擊註冊連結，也可開啟 `/shifufadmin?setup=1&next=%2Fm`。

### 安裝 APK（Android）

裝包後首次開啟是一個「伺服器」頁，流程只有三步：

1. 點「新增」，填閘道的 `IP 或網域:埠`（如 `192.168.1.23:3065`）。協定可寫 `http://` 或 `https://`，不寫預設 http；不寫埠時 http 補 3065、https 走標準 443；
2. 點「連線並儲存」—— 會先探活，連不上會當場說清楚是位址錯還是閘道沒開網路存取；
3. 彈出登入頁，輸入這台閘道的管理員帳號密碼（沒註冊過管理員的會變成「建立管理員」）。

**多台伺服器**：再點一次「新增」即可。每台的登入狀態各自獨立儲存 —— 切過去不用重新登入，切回來也一樣。入口在「設定 → 伺服器」，清單裡點哪台就切到哪台；**登入頁底部也有「換一臺伺服器」**，登出或被登出後不必先登入再找入口。

**APK 的已知限制**：

- 不寫協定時預設走 `http://` 區域網路位址，明文。風險面是「同一區域網路內可嗅探」，閘道本身仍然要管理員登入。想消除的話給閘道配 TLS（可用原生 HTTPS、反向代理或通道），在 App 裡填 `https://` 位址即可 —— 協定會原樣保留，憑證無效時探活會直接失敗。
- 介面隨 APK 版本走，不隨閘道升級。閘道升級後如果新增了頁面，要裝新版 APK 才看得到；純資料變化不受影響。

### 安裝 IPA（iOS）

Release 裡的 `Agent2API-<版本>.ipa` **預設是未簽名包** —— 蘋果不允許開發者隨意散佈可安裝的 App，未簽名包需要使用者用自己的 Apple ID 重簽一次。三條路：

| 方式 | 需要 | 有效期 |
| --- | --- | --- |
| **AltStore / SideStore / Sideloadly** | 一台電腦（首次）+ 免費 Apple ID | 7 天，到期重簽 |
| **Apple Developer Program** | $99/年，自己配憑證與描述檔 | 1 年 |
| **App Store / TestFlight** | $99/年 + 審核 | 長期 |

側載的具體步驟：把 `.ipa` 拖進 AltStore（或 SideStore），用 Apple ID 重簽後安裝。免費帳號限制：同時最多 3 個 App、每 7 天要重簽一次。

**iPhone 使用者如果只是想在手機上看閘道，直接用 Safari 開啟 `/m` 並「加入主畫面」即可**，不需要裝 IPA —— 觀感與原生應用幾乎一致，也省掉重簽的麻煩。

**IPA 的已知限制**：

- **應用內更新只能跳轉下載**：iOS 不允許 App 自己下載並安裝可執行程式碼，所以設定頁的「檢查更新」在 iOS 上提供「下載 IPA」（直連官方 CDN 下載 `.ipa` 供 AltStore / SideStore 或自簽安裝）與「官網下載頁」入口，不會像 Android 那樣直接在應用內下載覆蓋安裝。PWA 形態則走 Service Worker，重新整理即可。
- 區域網路 `http://` 閘道：`Info.plist` 已放開 ATS 明文限制並宣告了本機網路用途；首次連線時系統會跳「允許存取本機網路」，必須點允許，否則所有請求都會失敗且沒有提示。
- 其餘與 APK 相同：介面隨包版本走、協定預設 http。

### 安裝到主畫面（瀏覽器 / PWA）

可選，裝完就是全螢幕、無網址列。手機端「設定 → 安裝到桌面」裡直接給了入口：

- **Android / Chrome**：設定頁點「安裝到主畫面」（彈系統安裝框）；也可以走右上角選單 →「加入主畫面」/「安裝應用程式」
- **iOS / Safari**：Safari 沒有安裝介面，設定頁會寫明步驟 —— 分享 →「加入主畫面」

裝完從桌面圖示進入，直接落到手機端首頁。已在獨立視窗裡執行時，設定頁會顯示「已安裝」。

有新版本時頁面底部會浮出一條「重新啟動更新」：閘道升級後新版本的介面已經下好，點一下切過去（不點也不影響目前使用，下次開啟自然生效）。

> **為什麼沒有原生 App / 應用程式商店包**：手機端連的必然是**另一台機器上跑的閘道**（閘道要讀那台機器的登入態、寫它的設定檔，手機上跑不了）。它的本質是「遠端存取一個 HTTP 服務」，瀏覽器已經是最合適的載體 —— 同源認證、免安裝、跟著閘道一起升級。PWA 形態額外給了全螢幕與主畫面圖示，觀感與原生應用程式一致。
>
> **Service Worker（離線外殼）只在 `https` 或 `localhost` 下生效**：區域網路走的是 `http://<IP>`，瀏覽器不提供 SW，所以斷網時手機端打不開。這是瀏覽器的安全限制，不是功能缺失 —— 正常使用時閘道在線，不受影響。

### 能做什麼、不能做什麼

| 功能 | 手機端支援情況 |
| --- | --- |
| 報表與記錄 | 查看報表、帳號狀態、餘額、請求日誌和執行日誌 |
| 帳號與簽到 | 依提供商支援的方式以網頁登入、手機驗證碼或憑證新增帳號；啟停、改名、選擇代理、更新憑證、清除限流、刪除、簽到與查看記錄；管理員可查看已儲存的金鑰詳情 |
| 上游模型 | 取得與啟停目錄、管理自訂渠道 Key 群組與模型；線上測試可明確選擇帳號及閘道 Key；提供「上游模型」「測試與計價」兩個檢視 |
| 閘道 Key | 新增、編輯、複製、啟停和刪除；設定渠道與模型允許清單，並保留既有隱藏限制 |
| 代理與訂閱 | 管理及測試 HTTP / SOCKS5 代理、節點和群組；新增、編輯、更新和匯入訂閱；同步 Clash Verge 端點；下載、匯入、啟停核心（作用於閘道所在機器） |
| 路由 | 建立、編輯、分享、匯入及預演路由群組；設定特殊請求與錯誤處理 |
| AI 助手與聊天 | 完整助手對話、圖片及檔案、工具呼叫、歷史記錄與明確 Key 選擇；另保留上游聊天檢視，呼叫仍受所選 Key 權限限制 |
| 外掛與排程任務 | 完整外掛管理頁；建立、編輯、啟停和執行已安裝任務外掛的實例；腳本外掛編寫請用桌面或完整網頁端 |
| 隱私與設定 | 完整隱私遮罩、關鍵詞與規則、指紋清理和預覽；條件提示詞、用戶端識別、品牌及登入設定；轉發重試與逾時參數 |
| 雲端同步 | 設定 WebDAV / S3、測試連線、查看遠端、上傳、下載及匯入同步金鑰 |
| 仍需桌面或完整網頁端 | 匯入依賴本機用戶端的登入態、改寫接管設定、修改帳號原始憑證與完整限流規則、逐項領取福利、編輯完整模型能力、連接埠與資料保留設定 |

桌面端側欄底部有「手機端開啟」入口，點開即是同一個頁面。

### 外掛與排程任務執行環境

外掛頁可直接安裝相容的 Magpie / OpenCode v1 套件，並顯示 Bun 1.4.2 的下載狀態；需要時會自動下載並驗證執行環境，多個外掛共用一個 Bun 程序。此入口提供完整安裝與執行能力，舊版社群封存的 QEMU 診斷流程不再適用。

排程任務使用內嵌 QuickJS，不必另裝 Node.js 或 Bun。指令碼可在外掛宣告的網域範圍內使用完整 HTTP；重新導向逐次驗證，禁止本機與內網位址。通知同時需要外掛宣告及使用者授權。任務沿用實例選定的代理出口，代理失敗不會改為直連。安裝後請在介面檢查設定與授權，再按需啟用或手動執行。

### 從 WebDAV 或 S3 還原帳號金鑰

雲端同步只在本機沒有帳號金鑰時安裝遠端金鑰。若與 `account.key` 或有效的 `AGENT2API_ACCOUNT_KEY` 相同就沿用；不同則拒絕，以保護不在雲端快照內的本機資料。請還原到全新的資料目錄，或使用整庫加密備份遷移；不要刪除原金鑰。

### 選用的面板登入設定：OAuth 與 Cloudflare Turnstile

新版上游入口位於桌面「設定 → 帳戶 → 第三方登入」及手機「設定 → 第三方登入 (OAuth)」。先註冊管理員，再設定 Google / GitHub 的 client ID、secret 和面板外部位址；反向代理部署請填固定 HTTPS 位址，並登記共用回呼 `/api/panel/oauth/callback`。可綁定帳號，或設定 Google 已驗證電子郵件 / GitHub 使用者名稱允許清單。網頁可同分頁跳轉，桌面殼及手機應用可開啟外部瀏覽器、輪詢結果，再以短效一次性票據換取管理工作階段；與下列舊設定獨立。

既有設定保留在桌面「設定 → 帳戶 → 既有登入設定」，手機設定也保留對應編輯器。舊 OAuth 仍需受控固定 HTTPS 來源、`/api/panel/oauth/{google|github}/callback` 與同源網頁管理員 Cookie 主動綁定；只認 Google `sub` / GitHub 數字 `id`，同電子郵件不授權，修改來源或 client ID 會清除綁定。舊流程不向原生殼、APK 或阻擋 Cookie 的中轉傳遞登入票據，請用密碼或另設新版入口。兩套設定與綁定不會自動遷移或互相覆寫。OAuth、驗證碼設定及品牌寫入均要求管理員工作階段，普通閘道 Key 不能設定登入方式。

新版「設定 → 帳戶 → 機器人驗證」（手機也提供）可選 ALTCHA 或同源 Turnstile，分別控制桌面與網頁驗證；允許網域填實際承載驗證元件的主機名稱。尚未儲存新版驗證碼提供者設定時沿用舊設定；儲存提供者設定後依新版生效，僅修改桌面或網頁開關不會切換提供者。以下獨立靜態站台步驟僅適用於「既有登入設定」的舊 Turnstile。

預設 ALTCHA 不需外部服務。Turnstile 需要你控制的**獨立 HTTPS 靜態站台**；請勿使用面板或閘道的主機名稱，也不要在該站台代理 API、設定面板 Cookie 或儲存憑證。

1. 從面板的 `/api/panel/turnstile-widget` 下載 HTML，在靜態站台以 `/turnstile-widget.html` 原樣提供（`text/html`，允許面板嵌入）。面板的下載網址不能當成 iframe 網址。
2. 在 Cloudflare 建立 Turnstile widget，將**靜態站台的主機名稱**而非面板主機名稱加入允許清單。用戶端須能存取靜態站與 `challenges.cloudflare.com`；閘道須能透過 HTTPS 存取後者。
3. 保留管理員工作階段，在「設定 → 帳戶 → 既有登入設定 → 登入驗證方式」選擇 Turnstile，輸入 site key、secret key 與靜態站台的 `https://主機名稱`（不含連接埠或路徑）。啟用此端的人機驗證後，用私密視窗測試密碼登入。

伺服器必須同時驗證成功、精確的靜態站台主機名稱及 `action=agent2api_panel`。網路或驗證失敗不會略過驗證或切換到 ALTCHA。可從保留的工作階段改回 ALTCHA；Cloudflare 公開測試密鑰不傳回所需的 action，不能用來驗收正式登入。

## 星馳會話續接與百輪守護

在「插件 → 閘道擴充 → 星馳會話續接 · 百輪守護」選擇現有帳號並儲存。輪數壓縮支援 Responses、Chat Completions 與 Anthropic，預設超過 85 輪時生成摘要，錨點模式保留至少 30 輪，交接模式保留至少 12 輪。token 壓縮僅處理 Responses，預設門檻為 260000，每批摺疊 50000。

本儲存庫 3.6.10 伺服器熱修復採用 [xingchi-turn-guard v1.2.0](https://github.com/q80480305/xingchi-turn-guard/tree/30bcbcadda9373ce6117608cc4834d90439ecaed) 的 MIT 原始演算法。舊設定的開關與帳號範圍自動沿用，新參數採用預設值。僅改寫出站副本，摘要受字元上限限制，歷史細節可能省略。日誌只記錄策略、輪數與錨點。
