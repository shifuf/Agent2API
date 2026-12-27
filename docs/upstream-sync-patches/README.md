# 定制服务器插件文档联动

## 3.7.7 兼容预检补丁

本目录四份补丁分别覆盖提供商、网页提供商、定时任务和用量采集插件仓库的简体中文及英文指南。提供商补丁同时保留下面记录的 3.7.6 声明兼容说明。主项目已更新开发指南与内置 Plugin Builder Skill `1.0.12`。外部仓库仍待合入，官网模板与六语字典仍待取得正确源码后接入。

| 目标仓库 | 只读核对基线 | 补丁 |
| --- | --- | --- |
| ProvidersPlugin/Agent2Providers | `06f39dd8b81ffddc7bb4892c68c6e7eda00cdd4e` | [Agent2Providers.patch](./Agent2Providers.patch) |
| ProvidersPlugin/Agent2WebProviders | `8f031f655b978db66657299a05c6d4434a9924cd` | [Agent2WebProviders.patch](./Agent2WebProviders.patch) |
| ProvidersPlugin/Agent2TaskPlugins | `3881fba01295a57310d7f296cceab4412d757f68` | [Agent2TaskPlugins.patch](./Agent2TaskPlugins.patch) |
| ProvidersPlugin/Agent2LocalCollectors | `3f4b10766fae208e469af950cc5ef555af6883d1` | [Agent2LocalCollectors.patch](./Agent2LocalCollectors.patch) |

四份补丁均已对固定基线的临时副本执行应用检查。在对应仓库根目录执行 `git apply --check --unidiff-zero --whitespace=error <补丁绝对路径>`，再执行 `git apply --unidiff-zero --whitespace=error <补丁绝对路径>`。新增字段为可选最低主程序版本，目录增加兼容状态与缺失能力，提供商握手增加可选错误分类及默认错误例外。上游自 `3.7.7` 起提供本节预检，本定制服务器从纳入该同步切片的构建起采用。旧包的 `protocol: 1` 与 `abi: 1` 继续有效。

### 官网简体中文补充

上游 3.7.7 增加最低主程序版本与插件兼容预检，定制服务器从纳入该同步切片的构建起采用。三类插件可在包清单声明 `minAppVersion` 或 `min_app_version`，定时任务也可在脚本头部声明。官网和自定义源同步最低版本、ABI 和所需能力，宿主优先选择当前通道中兼容的最高版本，显示缺失能力与升级要求。提供商 `init` 可声明 `error_classifications` 与 `error_rules`，默认均为空数组。兼容旧包无需改动，采用新宿主特性时应同步实际最低版本并使用原始签名包。

### 官网 English 补充

Upstream 3.7.7 adds minimum host versions and plugin compatibility preflight. The custom server adopts them in builds containing the compatibility sync. All three plugin types accept `minAppVersion` or `min_app_version` in package manifests. Task script headers also accept the field. Mirror the minimum version, ABI and required capabilities in official and custom catalogs. The host chooses the highest compatible release in the active channel and shows missing capabilities and upgrade requirements. Provider `init` accepts optional `error_classifications` and `error_rules`, both defaulting to empty arrays. Existing compatible packages remain readable. Set the actual minimum version when using new host features and distribute original signed packages.

### 官网繁體中文補充

上游 3.7.7 新增最低主程式版本與外掛相容性預檢，客製伺服器從納入該同步切片的組建起採用。三類外掛可在套件清單宣告 `minAppVersion` 或 `min_app_version`，定時任務也可在腳本標頭宣告。官網與自訂來源同步最低版本、ABI 及所需能力，宿主優先選取目前通道中相容的最高版本，顯示缺少的能力及升級要求。提供商 `init` 可宣告 `error_classifications` 與 `error_rules`，預設皆為空陣列。既有相容套件無需修改，採用新宿主功能時應同步實際最低版本並使用原始簽章套件。

### 官网日本語補足

上流 3.7.7 では、必要なホストの最低バージョンとプラグイン互換性の事前確認が追加されました。カスタムサーバーは同期変更を含むビルドから採用します。3 種類のプラグインはパッケージマニフェストに `minAppVersion` または `min_app_version` を指定でき、タスクスクリプトのヘッダーでも指定できます。公式およびカスタムカタログにも最低バージョン、ABI、必要な機能を設定してください。ホストは現在のチャネルで動作する最新バージョンを選び、不足する機能と更新要件を表示します。提供元の `init` は省略可能な `error_classifications` と `error_rules` に対応し、初期値は空配列です。既存の互換パッケージはそのまま読み込めます。新機能を使う場合は実際の最低バージョンを揃え、元の署名済みパッケージを配布してください。

### 官网한국어 보충

업스트림 3.7.7에는 최소 호스트 버전과 플러그인 호환성 사전 검사가 추가되었습니다. 커스텀 서버는 동기화 변경을 포함한 빌드부터 적용합니다. 세 가지 플러그인 모두 패키지 매니페스트에 `minAppVersion` 또는 `min_app_version`을 선언할 수 있으며, 작업 스크립트 헤더에도 선언할 수 있습니다. 공식 및 사용자 지정 카탈로그에 최소 버전, ABI와 필요한 기능을 함께 기록하세요. 호스트는 현재 채널에서 호환되는 가장 높은 버전을 선택하고 누락된 기능과 업그레이드 요구 사항을 표시합니다. 공급자 `init`은 선택적 `error_classifications`와 `error_rules`를 지원하며 기본값은 빈 배열입니다. 기존 호환 패키지는 계속 읽을 수 있습니다. 새 호스트 기능을 사용할 때 실제 최소 버전을 일치시키고 원본 서명 패키지를 배포하세요.

### 官网Português (BR) complemento

A versão upstream 3.7.7 adiciona a versão mínima do host e a verificação prévia de compatibilidade dos plugins. O servidor personalizado adota esses recursos nas compilações que incluem a sincronização. Os três tipos de plugin aceitam `minAppVersion` ou `min_app_version` no manifesto do pacote. O cabeçalho dos scripts de tarefas também aceita o campo. Informe a versão mínima, a ABI e os recursos necessários nos catálogos oficiais e personalizados. O host seleciona a versão compatível mais recente do canal ativo e mostra os recursos ausentes e os requisitos de atualização. O `init` dos provedores aceita `error_classifications` e `error_rules` opcionais, ambos com listas vazias por padrão. Os pacotes compatíveis existentes continuam legíveis. Ao usar um novo recurso do host, informe a versão mínima real em todos os locais e distribua o pacote original assinado.

## 3.7.5 服务器兼容上游 3.7.6 声明的记录

以下记录为此前两份提供商指南补丁的来源。本目录的现有补丁已包含上述 3.7.7 内容，请按上节命令应用。目标文件有改动时，先比对记录基线和变更内容。

| 目标仓库 | 只读核对基线 | 补丁 |
| --- | --- | --- |
| ProvidersPlugin/Agent2Providers | `06f39dd8b81ffddc7bb4892c68c6e7eda00cdd4e` | [Agent2Providers.patch](./Agent2Providers.patch) |
| ProvidersPlugin/Agent2WebProviders | `8f031f655b978db66657299a05c6d4434a9924cd` | [Agent2WebProviders.patch](./Agent2WebProviders.patch) |

两份补丁均已用记录基线的公开文档副本验证应用。外部仓库待有写入权限的维护者合入。此变更仅影响提供商插件。

2026-12-27 只读访问记录为 `git ls-remote` 成功读取两个提供商仓库的 HEAD，文档通过固定 SHA 的 raw 或 jsDelivr 公开地址读取。当前工作区的 `vendor/Agent2Providers` 为独立仓库且缺少这些文档。本轮仅在主工作区准备补丁，外仓写入权限未验证。

## 官网接入

公开 `https://agent2api.dev/plugin-docs` 可访问。当前工作区缺少 Agent2API-Website 源码，已知同名 GitHub 路径也未返回可读仓库。取得源码后，在 `src/site/plugin-docs-content.ts` 的提供商协议说明处接入兼容性段落，在 `src/i18n/plugin-docs/` 中按现有结构分配以下六语内容，并预览各语言的 `/plugin-docs`。模板和字典的实际结构须以官网源码为准。

本轮只读查询的 `shifuf/Agent2API-Website`、`aimod-cc/Agent2API-Website` 和 `Agent2API/Agent2API-Website` 均返回 `Repository not found`。公开页面内容不能确认模板与字典的源码结构，实际文件补丁需在取得正确仓库路径和访问后生成。

### 简体中文

含修复提交 `569147e7` 的定制 3.7.5 服务器严格校验上游 3.7.6 的 `desktop_credentials` 和 `webview_capture` 声明。前者须配对 `desktop.credentials.declarative.v1`、`accounts.cas.v1` 和 `login.forms.v1`，后者须配对 `login.webview-capture.v1` 和 `login.forms.v1`。本机凭据与内嵌网页采集需兼容桌面宿主，请提供服务器可用的登录方式。内置回调按完整 ID 保留，网关仍校验来源、方法索引、地址和端口。要求 `crypto.pow.v1` 的包无法安装或更新。兼容旧包无需改动。先部署含修复的构建，再安装含新声明的原始签名包。

### English

Custom 3.7.5 server builds containing fix `569147e7` strictly validate upstream 3.7.6 declarations `desktop_credentials` and `webview_capture`. Pair the first with `desktop.credentials.declarative.v1`, `accounts.cas.v1` and `login.forms.v1`, and the second with `login.webview-capture.v1` and `login.forms.v1`. Local credentials and embedded web capture require a compatible desktop host. Provide a login method that works on the server. Only exact built-in callback IDs are reserved, and the gateway validates origins, method indices, addresses and ports. Packages requiring `crypto.pow.v1` are rejected on installation and update. Existing compatible packages need no edits. Deploy a build containing the fix before installing an original signed package with the new declarations.

### 繁體中文

包含修正提交 `569147e7` 的客製 3.7.5 伺服器會嚴格驗證上游 3.7.6 的 `desktop_credentials` 與 `webview_capture` 宣告。前者須搭配 `desktop.credentials.declarative.v1`、`accounts.cas.v1` 和 `login.forms.v1`，後者須搭配 `login.webview-capture.v1` 和 `login.forms.v1`。本機憑證和內嵌網頁擷取需要相容的桌面宿主，請提供伺服器可用的登入方式。內建回呼僅保留完整 ID，閘道仍會驗證來源、方法索引、位址與連接埠。要求 `crypto.pow.v1` 的套件無法安裝或更新。既有相容套件無需修改。請先部署包含修正的組建，再安裝含有新宣告的原始簽章套件。

### 日本語

修正コミット `569147e7` を含むカスタム版 3.7.5 サーバーは、上流 3.7.6 の `desktop_credentials` と `webview_capture` 宣言を厳密に検証します。前者には `desktop.credentials.declarative.v1`、`accounts.cas.v1`、`login.forms.v1`、後者には `login.webview-capture.v1` と `login.forms.v1` が必要です。ローカル資格情報の読み取りと組み込み Web ビューでの取得には、対応するデスクトップホストが必要です。サーバーで使えるログイン方法も用意してください。組み込みコールバックの予約は ID の完全一致に限られます。ゲートウェイはオリジン、メソッドのインデックス、アドレス、ポートを引き続き検証します。`crypto.pow.v1` を要求するパッケージはインストールや更新ができません。既存の互換パッケージの変更は不要です。修正を含むビルドをデプロイしてから、新しい宣言を含む署名済みの元のパッケージをインストールしてください。

### 한국어

수정 커밋 `569147e7`을 포함한 커스텀 3.7.5 서버는 업스트림 3.7.6의 `desktop_credentials`와 `webview_capture` 선언을 엄격하게 검증합니다. 전자에는 `desktop.credentials.declarative.v1`, `accounts.cas.v1`, `login.forms.v1`이 필요하고, 후자에는 `login.webview-capture.v1`과 `login.forms.v1`이 필요합니다. 로컬 자격 증명 읽기와 내장 웹 캡처에는 호환되는 데스크톱 호스트가 필요합니다. 서버에서 사용할 수 있는 로그인 방법도 제공하세요. 기본 제공 콜백 ID는 정확히 일치하는 ID만 예약되며, 게이트웨이는 출처, 메서드 인덱스, 주소와 포트를 계속 검증합니다. `crypto.pow.v1`이 필요한 패키지는 설치하거나 업데이트할 수 없습니다. 기존 호환 패키지는 수정할 필요가 없습니다. 수정이 포함된 빌드를 배포한 후 새 선언이 포함된 원본 서명 패키지를 설치하세요.

### Português (BR)

As versões personalizadas do servidor 3.7.5 que incluem a correção `569147e7` validam rigorosamente as declarações `desktop_credentials` e `webview_capture` da versão upstream 3.7.6. A primeira exige `desktop.credentials.declarative.v1`, `accounts.cas.v1` e `login.forms.v1`. A segunda exige `login.webview-capture.v1` e `login.forms.v1`. A leitura de credenciais locais e a captura da Web incorporada exigem um host de desktop compatível. Ofereça também um método de login que funcione no servidor. Apenas os IDs exatos dos callbacks integrados são reservados. O gateway continua validando origens, índices de métodos, endereços e portas. O servidor rejeita a instalação e a atualização de pacotes que exigem `crypto.pow.v1`. Os pacotes compatíveis existentes dispensam alterações. Implante uma versão com a correção antes de instalar um pacote original assinado com as novas declarações.
