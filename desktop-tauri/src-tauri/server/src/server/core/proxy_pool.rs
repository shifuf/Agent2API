//! 出网代理池：集中管理一组**命名代理**（手动填的 / 引用 EasyClash 的 /
//! 订阅节点镜像），账号的 proxy 字段可以按 id 引用它们（`{source:'pool', proxyId}`）。
//!
//! ── 为什么要有它（对照 OmniProxy 的 proxies 表）──────────────
//! 改造前代理只能**逐个账号**配：同一个出口用在三个账号上就要填三遍，
//! 改一次端口要改三处；也看不到「这个出口到底通不通、出口 IP 是多少」——
//! 出口测试只有账号弹窗里那一处入口。代理池把「出口」抽成独立实体：
//! 配一次、测一次、多个账号引用，账号记录里只留一个 id。
//!
//! ── 存储：kv 的 `proxyPool` 键（不是独立表）────────────────────
//! 条目数量级是几个到几十个、无查询需求（永远是整份读、整份写），
//! 与 `scheduledTasks` / `desktopSettings` 同一类零散状态 —— 按项目约定
//! 落 `kv` 的固定键（登记在 `db::schema::RESERVED_KV_KEYS`，否则
//! `config::save_raw` 写一次配置就会把它删掉）。不新增表也就**不动 schema
//! 版本**：`db::schema` 的模块头把「表只增不改」的成本讲得很清楚，这里没有
//! 需要索引/约束的字段，不值得为它推一个版本。
//!
//! ── 三种来源（对标 OmniProxy 的 proxies 表）────────────────────
//!   manual  手填 `{protocol, host, port, username, password}`；
//!   clash   **从 EasyClash 同步进来**的镜像记录 `{listenerUid}`：名称 / 端口 /
//!           启用状态全部跟随 Clash（端口实时读取，见 `core::clash` 的「严格镜像」
//!           说明），因此名称与端口**本地不可改不可删** —— 想改去 EasyClash 改，
//!           想删去 EasyClash 删（下一次同步会把它从池里摘掉）。这条只读语义照
//!           OmniProxy 的 `imported_clash_listeners` 分支实现（它的 PUT/DELETE
//!           对同步来的记录一律 400「请在 EasyClash 中修改」）；
//!   subscription  **订阅节点镜像**（内核拉到订阅后同步进来，见 `core::sub_kernel`）：
//!           条目存 `{providerId, node, port}`，地址是内核起的本地监听器
//!           （http://127.0.0.1:端口），端口注册表持久在内核目录里、重启不漂移。
//!           与 clash 同为**只读镜像** —— 名称 / 端口跟随订阅与内核，本地不可改
//!           不可删（要改去「订阅管理」操作，下一次同步会镜像回来）。
//!
//! ── `localDisabled`：镜像条目的本地开关（启用列不再只读）────────
//! 名称与端口必须跟随来源侧，但**「这条本端用不用」是用户自己的事**：某条节点
//! 常年不通、或只是暂时不想用它，用户要能在「网络代理」页把它关掉 —— 不必去
//! EasyClash 关监听器、也不必改订阅里的节点。所以镜像条目多一个可选字段：
//!   · `localDisabled: true` = 本页禁用。它**只在本端生效**：有效启用为
//!     「来源侧启用 ∧ 非本地禁用」（`is_enabled`），引用解析、监听器分配、
//!     展示都按它算；
//!   · 为什么不直接改写 `enabled`：那个字段是来源侧的镜像值，下一次同步就会
//!     被写回来（`sync_clash` 按 uid 更新名称与启用），开关会自己弹回去；
//!   · 禁用一条**订阅节点**会连带收掉它的本地监听端口（关闭流程，见
//!     `api::proxies::pool_enable` 与 `reconcile_listeners`）：内核不再为被
//!     禁用的节点开监听器 —— 禁用的语义就是「这个端口不再听着」，只留一个
//!     标记会让端口继续开着、地址看着能用而实际没人用它。
//!     manual / clash 没有本机端口（clash 的端口在 EasyClash 手里），
//!     禁用只影响本端的取用。
//!
//! ── 端口跟随引用（双向对账，`api::proxies::reconcile_listeners`）────
//! 专用端口服务账号转发与更新、下载等服务线路（引用合集见 `usage`）。新增
//! 引用补监听器，失去全部引用则回收端口；账号或更新线路保存后对账，缺口
//! 非空才投内核重建。测试走统一测试口，不参与引用统计。
//!
//! ── 测试走统一测试口（不占节点端口）────────────────────────
//! 内核里有一个固定的「测试口」监听器，背后是 select 策略组（成员 = 全部
//! 节点）：「测试」= 把组切到目标节点 → 从测试口发请求（见
//! `sub_kernel::runtime::select_test_node`），**不为被测节点开专用端口**。
//! 于是「先测一个节点、测通了再决定给哪个账号用」这条最自然的用法零成本 ——
//! 曾经为此存在的 `pinned`（测试前把条目钉住、请内核补建、等端口写回）
//! 整套机制随之退役。专用端口只服务被账号或服务线路引用的节点（lazy listeners）；
//! 未引用的节点条目端口为 null（「未分配端口」），这是正常状态而不是待补建的缺口。

//! ── 同步（`sync_clash`，对标 OmniProxy 的 syncClashVergeListeners）──
//! 把 Clash 当前的出口集合**整体镜像**进池：新出口插入、已有出口按 uid 更新
//! （名称 / 启用）、Clash 侧已消失的摘掉。手动条目不受影响。触发点两处：
//! `GET /api/proxies/pool` 进来时自动同步一次（OmniProxy 的 `router.get('/proxies')`
//! 也是这么做的 —— 「Clash 里加了出口，打开页面就能看到」不必再点一次按钮），
//! 以及页面上的「同步 EasyClash」按钮（手动强制一次）。
//! **镜像是全量的**：用户在池里看到的就是 Clash 当前的出口集合，不存在
//! 「半套」状态；这也意味着在 Clash 侧删掉一个出口，引用它的账号会解析失败并
//! 回退直连（与「账号直接引用 Clash 监听器」时的行为完全一致）。
//!
//! 与 OmniProxy 的一处**有意差异**：同步集合包含 Clash 的**混合端口**
//! （`__mixed__`，即「按规则分流」那个入口）。OmniProxy 只导手动监听器，而
//! workbuddy 的账号代理下拉从一开始就把混合端口列为第一项（见 `clash.rs` 的
//! `clash_proxy_options`）—— 不导入它，「按规则分流」这条最常用的出口在池里
//! 就没有任何可引用的条目，等于功能倒退。
//!
//! ── 解析复用账号代理那一条链，不另写一份 ──────────────────────
//! 条目 → 构造出与账号 `proxy` 字段同形的 config → 交给
//! `core::proxies::resolve_account_proxy`。于是「Clash 监听器被删了」
//! 「端口非法」这些失败形态与账号侧逐字一致，前端显示与排障口径只有一套。
//! 反向的依赖（proxies.rs 解析 pool 引用时回来查池）见 `core::proxies` 的
//! `pool` 分支 —— 条目自身只可能是 clash / manual（归一里挡掉了嵌套引用），
//! 不存在递归。
//!
//! ── 测试结果为什么也进条目 ────────────────────────────────────
//! `lastTest`（成功与否 / 出口 IP / 耗时 / 时刻）在测试后落库：重启、切页、
//! 换设备打开都能看到「上次测出来是什么」。它只是**展示用的历史事实**，
//! 不参与选路 —— 转发不会因为上次测试失败就跳过某个出口（判断出口可用性
//! 的唯一权威是实际请求的结果，测试结果只回答「上次手测时通不通」）。

use std::sync::{Mutex, MutexGuard, OnceLock};

use serde_json::{json, Value};

use crate::server::core::proxies::{resolve_account_proxy, ProxyResolution};
use crate::server::db::Db;
use crate::server::logging;

pub mod usage;
mod import;

/// `kv` 表里的键名（保留键，见 `db::schema::RESERVED_KV_KEYS`）
pub const KV_KEY: &str = "proxyPool";

/// 名称 / 主机的长度上限（与账号代理的 MAX_* 同量级；名称要出现在下拉与表格里）
const MAX_NAME_LENGTH: usize = 60;
const MAX_LABEL_LENGTH: usize = 100;

/// 进程级库句柄（照 `core::task_state` 的形态：bootstrap 时 install 一次）
static DB: OnceLock<Option<Db>> = OnceLock::new();
static MUTATIONS: Mutex<()> = Mutex::new(());

fn mutation_lock() -> MutexGuard<'static, ()> {
    MUTATIONS.lock().unwrap_or_else(|error| error.into_inner())
}

/// 接线（`ServerState::bootstrap` 调用）。重复调用无副作用。
pub fn install(db: Option<Db>) {
    let _ = DB.set(db);
}

fn database() -> Result<&'static Db, String> {
    DB.get()
        .and_then(Option::as_ref)
        .ok_or_else(|| "代理池数据库不可用".to_string())
}

// ─── 存取 ───────────────────────────────────────────────────

/// 读全部条目（原始形态，`items` 数组；库不可用/无记录/解析失败都给空表）。
///
/// 解析失败按空表处理而不是报错：库里的这行只可能被外部工具改坏，
/// 用户界面上的表现是「代理池空了」——比整个页面报错更可恢复（重新加一条即可）。
fn read_items() -> Vec<Value> {
    let Some(db) = DB.get().and_then(Option::as_ref) else {
        return Vec::new();
    };
    db.with(|conn| {
        conn.query_row("SELECT value FROM kv WHERE key = ?1", [KV_KEY], |row| {
            row.get::<_, String>(0)
        })
        .ok()
    })
    .flatten()
    .and_then(|text| serde_json::from_str::<Value>(&text).ok())
    .and_then(|value| value.get("items").and_then(Value::as_array).cloned())
    .unwrap_or_default()
}

/// 全部条目的**原始形态**（`core::proxy_rotate` 的读入口）。
///
/// 轮询档要按池的实时状态算候选（新增 / 删除 / 禁用都要立刻反映到下一次取用），
/// 而那份计算只需要条目本身；公开形态（`describe_item`）要解析出口、成本高一个
/// 量级，不适合逐请求调用。给原始形态而不是包一层轮询专用访问器，是为了让
/// 「哪些条目能轮询」这条判据只留在 `proxy_rotate` 一处。
pub(crate) fn raw_items() -> Vec<Value> {
    read_items().into_iter().filter(is_supported).collect()
}

/// 整份写回（增删改都走它；条目数量小，整份重写的开销可忽略）
fn write_items(items: &[Value]) -> Result<(), String> {
    let _usage_guard = crate::server::core::usage_query::config::lock();
    let db = database()?;
    let text = serde_json::to_string(&json!({ "items": items }))
        .map_err(|error| format!("编码代理池失败: {error}"))?;
    let written = db
        .with(|conn| {
            conn.execute(
                "INSERT INTO kv (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                rusqlite::params![KV_KEY, text],
            )
            .map(|_| ())
            .map_err(|error| format!("保存代理池失败: {error}"))
        })
        .ok_or_else(|| "代理池数据库不可用".to_string())?;
    written?;
    crate::server::core::panel_events::notify(crate::server::core::panel_events::Change::Proxies);
    // 保留键不走 `config::update`，显式通知自动同步（见 cloud_sync::auto_sync）
    crate::server::core::cloud_sync::auto_sync::notify_change();
    Ok(())
}

// ─── 正规化与校验 ───────────────────────────────────────────

fn clean_string(value: Option<&Value>, max: usize) -> String {
    let Some(Value::String(text)) = value else {
        return String::new();
    };
    text.trim().chars().take(max).collect()
}

/// 1..65535 的整数（数字或数字字符串，口径与 `core::proxies::valid_port` 一致）
fn valid_port(value: Option<&Value>) -> Option<u16> {
    let number = match value {
        Some(Value::Number(number)) => number.as_f64()?,
        Some(Value::String(text)) => text.trim().parse::<f64>().ok()?,
        _ => return None,
    };
    if !number.is_finite() || number.fract() != 0.0 || !(1.0..=65535.0).contains(&number) {
        return None;
    }
    Some(number as u16)
}

fn text_of(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

/// 把 API 输入（新建 / 编辑的整份表单）归一成一条**手动**池条目。
///
/// `existing` 是编辑时的旧条目（新建传 None）：`id` / `createdAt` / `lastTest`
/// 从旧条目沿用，其余字段一律按本次输入覆盖（与账号「页面表单整份提交」同语义，
/// 前端编辑时会回显密码，不存在「空 = 保留」的隐式行为）。
///
/// **只产出 manual 条目**：clash 来源的条目由同步产生（见 `sync_clash`），
/// subscription 来源的条目由内核的节点同步产生（见 `sync_subscription_nodes`），
/// 从 API 进来的这两种形状一律拒绝 —— 否则会凭空造出一条「不属于任何同步
/// 集合的镜像记录」，而它下次同步就会被摘掉，等于用户白填一次。
fn normalize_item(input: &Value, existing: Option<&Value>) -> Result<Value, String> {
    let Some(object) = input.as_object() else {
        return Err("代理条目必须是对象".to_string());
    };
    if is_clash_item(input) {
        return Err("EasyClash 出口由「同步 EasyClash」自动导入，不能手工新建".to_string());
    }
    if !is_manual_item(input) {
        return Err("订阅节点由订阅功能自动导入，不能手工新建".to_string());
    }
    let name = clean_string(object.get("name"), MAX_NAME_LENGTH);
    if name.is_empty() {
        return Err("请填写代理名称".to_string());
    }
    let protocol = clean_string(object.get("protocol"), 10).to_lowercase();
    let protocol = if protocol.is_empty() { "http".to_string() } else { protocol };
    if protocol != "http" && protocol != "socks5" {
        return Err("代理协议只支持 http 或 socks5".to_string());
    }
    let host = crate::server::core::proxies::normalize_host(object.get("host").and_then(Value::as_str).unwrap_or(""))?;
    let non_direct = crate::server::core::proxies::normalize_non_direct(
        object.get("nonDirect").or_else(|| existing.and_then(|item| item.get("nonDirect"))),
    )?;
    let Some(port) = valid_port(object.get("port")) else {
        return Err("代理端口必须是 1-65535 的整数".to_string());
    };
    let now = logging::now_ms();
    let id = existing.map(|item| text_of(item, "id")).unwrap_or_default();
    let id = if id.is_empty() { new_id() } else { id };
    let created_at = existing
        .and_then(|item| item.get("createdAt"))
        .and_then(Value::as_i64)
        .unwrap_or(now);
    // 测试结果保留为历史事实，时刻由界面显示，不参与实际选路。
    let last_test = existing
        .and_then(|item| item.get("lastTest"))
        .cloned()
        .unwrap_or(Value::Null);
    Ok(json!({
        "id": id,
        "name": name,
        "source": "manual",
        "enabled": !matches!(object.get("enabled"), Some(Value::Bool(false))),
        "protocol": protocol,
        "host": host,
        "port": port,
        "username": crate::server::core::proxies::normalize_credential(object.get("username"))?,
        "password": crate::server::core::proxies::normalize_credential(object.get("password"))?,
        "nonDirect": non_direct,
        "createdAt": created_at,
        "updatedAt": now,
        "lastTest": last_test,
    }))
}

/// 新条目的 id：`px_<毫秒>_<8 位随机>`。随机段与 `upstream::request` 的
/// 请求 id 同一手法（RandomState 的随机种子），不引第三方依赖。
fn new_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u64(logging::now_ms() as u64);
    hasher.write_u64(std::process::id() as u64);
    let suffix = (hasher.finish() & 0xffff_ffff) as u32;
    format!("px_{}_{suffix:08x}", logging::now_ms())
}

// ─── 条目状态判定（本地禁用位 / 有效启用）────────────────────

/// 本地禁用位（`localDisabled: true`；缺键 / false 一律按未禁用）。
///
/// 只对**镜像条目**（clash / subscription）有意义 —— manual 条目的 `enabled`
/// 就是用户自己的开关，不需要第二个字段（见模块头 localDisabled 一节）。
pub fn is_locally_disabled(item: &Value) -> bool {
    matches!(item.get("localDisabled"), Some(Value::Bool(true)))
}

/// 条目的**有效**启用状态：来源侧启用 ∧ 非本地禁用。
///
/// 「这条代理现在能不能用」全项目都按它算（引用解析、监听器分配、列表展示）——
/// 少一处就会冒出「界面显示已禁用、转发却还在用它」这类谁也解释不清的状态。
/// manual 条目没有本地禁用位，退化成 `enabled` 本身。
pub fn is_enabled(item: &Value) -> bool {
    is_supported(item)
        && !is_locally_disabled(item)
        && !matches!(item.get("enabled"), Some(Value::Bool(false)))
}

// ─── 解析（给 core::proxies 的 pool 分支与 describe 共用）──────

/// 把条目解析成可用的出口（复用账号代理那条链，见模块头）。
///
/// 返回 None 只发生在条目形状残缺到连 config 都拼不出时（手工改坏的库）；
/// 正常条目一定拿到 `Resolved` / `Failed` 二选一。
///
/// **subscription 分支不经过账号代理那条链**：节点地址是内核起的本地监听器
/// （http://127.0.0.1:端口），端口存在条目自身里（内核的端口注册表在同步时
/// 写进来的），直接构造 Resolved —— 不查内核状态（内核停了时条目照常显示，
/// 转发层的「连接被拒」错误自然会冒出来）；节点从订阅里消失（同步摘掉端口）
/// 才是 Failed。
pub fn resolve_item(item: &Value) -> Option<ProxyResolution> {
    if !is_supported(item) {
        return Some(ProxyResolution::Failed("不支持的代理来源".to_string()));
    }
    let source = text_of(item, "source");
    let config = if source == "clash" {
        json!({ "source": "clash", "listenerUid": text_of(item, "listenerUid") })
    } else if source == "subscription" {
        let Some(port) = valid_port(item.get("port")) else {
            // 无引用或内核重建中的节点没有端口，与所属订阅已移除分开报错
            //
            // 「没有端口」是未引用节点的**正常状态**而不是待补建的缺口：
            // 测试走统一测试口（见模块头），不再需要端口；地址只在「真在用」
            // 时存在。
            let node_alive =
                crate::server::core::subscriptions::ids().contains(&text_of(item, "providerId"));
            return Some(ProxyResolution::Failed(if node_alive {
                "该节点的监听端口尚未就绪（在账号或更新设置中选中并保存后，内核会自动分配端口；已保存的请稍等或检查内核状态）".to_string()
            } else {
                "订阅节点已不存在（订阅更新后节点被移除，等下一次同步或重新订阅）".to_string()
            }));
        };
        return Some(ProxyResolution::Resolved(
            crate::server::core::proxies::ResolvedProxy {
                source: "pool".to_string(),
                protocol: "http".to_string(),
                host: "127.0.0.1".to_string(),
                port: Some(port),
                username: String::new(),
                password: String::new(),
                label: String::new(),
                non_direct: false,
            },
        ));
    } else {
        json!({
            "source": "custom",
            "protocol": text_of(item, "protocol"),
            "host": text_of(item, "host"),
            "port": item.get("port").cloned().unwrap_or(Value::Null),
            "username": text_of(item, "username"),
            "password": text_of(item, "password"),
            "nonDirect": item.get("nonDirect").cloned().unwrap_or(Value::Bool(false)),
        })
    };
    resolve_account_proxy(Some(&config))
}

/// 池引用的解析（`core::proxies` 的 pool 分支调它）。
///
/// 三态（`Err` 的两种分开报：用户看到「已禁用」才会想到去代理页启用它，
/// 而「不存在」提示的是「被谁删了」）：
///   `Ok(proxy)` 出口可用；
///   `Err(原因)` 条目不存在 / 被禁用 / 解析失败 —— 调用方原样报出去
///               （账号列表的「代理异常」气泡、转发时回退直连的日志）。
pub fn resolve_reference(
    proxy_id: &str,
) -> Result<crate::server::core::proxies::ResolvedProxy, String> {
    let Some(item) = find_raw(proxy_id) else {
        return Err(format!("代理「{proxy_id}」不存在或已被删除"));
    };
    if !is_supported(&item) {
        return Err("不支持的代理来源".to_string());
    }
    if !is_enabled(&item) {
        return Err(format!(
            "代理「{}」已禁用（在「网络代理」页启用它）",
            display_name(&item, proxy_id)
        ));
    }
    match resolve_entry(&item, proxy_id) {
        Ok(proxy) => Ok(proxy),
        Err(error) if is_clash_item(&item) => {
            // EasyClash 同端口刚更换节点但尚未打开界面触发列表同步时，
            // 顺手做一次对账；若原地迁移成功（沿用原 proxy_id），直接重解析生效。
            if sync_clash(false).changes > 0 {
                if let Some(refreshed) = find_raw(proxy_id) {
                    if !is_enabled(&refreshed) {
                        return Err(format!(
                            "代理「{}」已禁用（在「网络代理」页启用它）",
                            display_name(&refreshed, proxy_id)
                        ));
                    }
                    return resolve_entry(&refreshed, proxy_id);
                }
            }
            Err(error)
        }
        Err(error) => Err(error),
    }
}

pub fn resolve_for_test(proxy_id: &str) -> Result<crate::server::core::proxies::ResolvedProxy, String> {
    let Some(item) = find_raw(proxy_id) else { return Err(format!("代理「{proxy_id}」不存在或已被删除")); };
    match resolve_entry(&item, proxy_id) {
        Ok(proxy) => Ok(proxy),
        Err(error) if is_clash_item(&item) => {
            if sync_clash(true).changes > 0 {
                if let Some(refreshed) = find_raw(proxy_id) {
                    return resolve_entry(&refreshed, proxy_id);
                }
            }
            Err(error)
        }
        Err(error) => Err(error),
    }
}

fn display_name(item: &Value, fallback: &str) -> String {
    let name = text_of(item, "name");
    if name.is_empty() {
        fallback.to_string()
    } else {
        name
    }
}

fn resolve_entry(
    item: &Value,
    proxy_id: &str,
) -> Result<crate::server::core::proxies::ResolvedProxy, String> {
    let name = display_name(item, proxy_id);
    match resolve_item(item) {
        Some(ProxyResolution::Resolved(mut proxy)) => {
            // label 换成用户自己起的名字（账号代理列 / 出口测试结果都读它）：
            // 「香港节点」比底层的 `http://127.0.0.1:7890` 更好认；
            // 实际地址仍在 host / port 字段里（测试响应会带出去）
            proxy.label = name;
            Ok(proxy)
        }
        Some(ProxyResolution::Failed(reason)) => Err(format!("代理「{name}」不可用: {reason}")),
        None => Err(format!("代理「{name}」配置不完整")),
    }
}

// ─── 公开形态 ───────────────────────────────────────────────

fn is_deletable_with(item: &Value, snapshot: &crate::server::core::clash::ClashSnapshot) -> bool {
    !is_subscription_item(item) && (!is_clash_item(item) || !snapshot.contains_listener(&text_of(item, "listenerUid")))
}

fn describe_item_with(item: &Value, snapshot: &crate::server::core::clash::ClashSnapshot) -> Value {
    let source = text_of(item, "source");
    let (resolved, resolve_error) = match resolve_item(item) {
        Some(ProxyResolution::Resolved(proxy)) => (
            json!({
                "protocol": proxy.protocol,
                "host": proxy.host,
                "port": proxy.port_json(),
                "label": proxy.label,
            }),
            Value::Null,
        ),
        Some(ProxyResolution::Failed(reason)) => (Value::Null, Value::String(reason)),
        None => (Value::Null, Value::String("配置不完整".to_string())),
    };
    json!({
        "id": text_of(item, "id"),
        "name": text_of(item, "name"),
        "source": source,
        "deletable": is_deletable_with(item, snapshot),
        "nonDirect": item.get("nonDirect").and_then(Value::as_bool).unwrap_or(false),
        // 有效启用（来源侧启用 ∧ 非本地禁用）：前端拿它当开关的值
        "enabled": is_enabled(item),
        "sourceEnabled": !matches!(item.get("enabled"), Some(Value::Bool(false))),
        // 本地禁用位（只对镜像条目有意义）：前端据此区分「来源侧关着」与
        // 「本页关着」两种 off —— 前者点不动（改它要去 EasyClash），后者
        // 是本页的开关，点一下就恢复
        "localDisabled": is_locally_disabled(item),
        // manual 的字段原样带出（编辑弹窗要回显，含密码 —— 与账号代理表单同一口径：
        // 那是本机自己的配置，账号记录里的代理密码同样是明文存的）
        "protocol": text_of(item, "protocol"),
        "host": text_of(item, "host"),
        "port": item.get("port").cloned().unwrap_or(Value::Null),
        "username": text_of(item, "username"),
        "password": text_of(item, "password"),
        // clash 的引用 uid（编辑弹窗选中它 + 前端标注「来自 EasyClash」）
        "listenerUid": text_of(item, "listenerUid"),
        // subscription 的引用信息（前端标注节点属于哪条订阅 + 同步时定位条目）
        "providerId": text_of(item, "providerId"),
        "node": text_of(item, "node"),
        "createdAt": item.get("createdAt").cloned().unwrap_or(Value::from(0)),
        "updatedAt": item.get("updatedAt").cloned().unwrap_or(Value::from(0)),
        "lastTest": item.get("lastTest").cloned().unwrap_or(Value::Null),
        "resolved": resolved,
        "resolveError": resolve_error,
    })
}

/// 最新全量列表（公开形态）。写操作也返回它 —— 与模型管理页的写接口同约定：
/// 前端就地替换，不必再拉一次。
pub fn list() -> Vec<Value> {
    let snapshot = crate::server::core::clash::clash_snapshot();
    raw_items().iter().map(|item| describe_item_with(item, &snapshot)).collect()
}

fn find_raw(id: &str) -> Option<Value> {
    if id.is_empty() {
        return None;
    }
    read_items()
        .into_iter()
        .find(|item| item.get("id").and_then(Value::as_str) == Some(id))
}

// ─── 写操作 ─────────────────────────────────────────────────

pub fn create_batch(input: &Value) -> Result<Value, String> {
    import::create(input)
}

pub fn create(input: &Value) -> Result<Vec<Value>, String> {
    let _guard = mutation_lock();
    let item = normalize_item(input, None)?;
    let mut items = read_items();
    // 新条目排在最前（与账号页「新加的看得见」一致；代理数量少，没有再排序的价值）
    items.insert(0, item.clone());
    write_items(&items)?;
    logging::log(
        "[Proxies]",
        &format!("✅ 新增代理「{}」", text_of(&item, "name")),
    );
    Ok(list())
}

/// 该条目是否来自 Clash 同步（只读镜像）。写操作一律先过它。
fn is_manual_item(item: &Value) -> bool {
    matches!(item.get("source"), None | Some(Value::Null))
        || matches!(
            item.get("source").and_then(Value::as_str),
            Some("" | "manual" | "custom")
        )
}

fn is_supported(item: &Value) -> bool {
    item.is_object() && (is_manual_item(item) || is_clash_item(item) || is_subscription_item(item))
}

fn is_clash_item(item: &Value) -> bool {
    text_of(item, "source") == "clash"
}

/// 该条目是否为订阅节点镜像（只读镜像，见模块头 subscription 一节）
fn is_subscription_item(item: &Value) -> bool {
    text_of(item, "source") == "subscription"
}

/// 只读条目（Clash 同步 / 订阅镜像）的判定 —— 写操作与前端启停都按它挡。
fn is_readonly(item: &Value) -> bool {
    is_clash_item(item) || is_subscription_item(item)
}

/// 只读条目被写操作命中时的统一提示（照 OmniProxy 的文案）
const CLASH_READONLY_HINT: &str =
    "该代理来自 EasyClash 同步（名称 / 端口 / 启用都跟随 Clash），请到 EasyClash 中修改";

/// 订阅节点的只读提示（与 Clash 那条同一形态；改去「订阅管理」）
const SUBSCRIPTION_READONLY_HINT: &str =
    "该节点来自订阅（名称 / 端口 / 启用跟随订阅与内核），请在「订阅管理」修改";

fn readonly_hint(item: &Value) -> String {
    if is_subscription_item(item) {
        SUBSCRIPTION_READONLY_HINT.to_string()
    } else {
        CLASH_READONLY_HINT.to_string()
    }
}

pub fn update(input: &Value) -> Result<Vec<Value>, String> {
    let _guard = mutation_lock();
    let id = clean_string(input.get("id"), MAX_LABEL_LENGTH);
    if id.is_empty() {
        return Err("缺少代理 id".to_string());
    }
    let mut items = read_items();
    let Some(index) = items
        .iter()
        .position(|item| item.get("id").and_then(Value::as_str) == Some(id.as_str()))
    else {
        return Err(format!("代理「{id}」不存在"));
    };
    if is_readonly(&items[index]) {
        return Err(readonly_hint(&items[index]));
    }
    let next = normalize_item(input, Some(&items[index]))?;
    items[index] = next.clone();
    write_items(&items)?;
    logging::log(
        "[Proxies]",
        &format!("✅ 更新代理「{}」", text_of(&next, "name")),
    );
    Ok(list())
}

/// 启用 / 禁用的结果（`api::proxies::pool_enable` 读它决定要不要联动内核）
pub struct EnabledChange {
    /// 条目的展示名（提示文案用）
    pub name: String,
    /// manual | clash | subscription（只有 subscription 需要内核联动）
    pub source: String,
    /// 变更前端口是否在监听（订阅节点的关闭流程判据；其它来源恒 false）
    pub had_port: bool,
    /// 变更后的有效启用状态
    pub enabled: bool,
}

/// 行内启用 / 禁用一条池条目（三种来源都放行，写法各不相同）。
///
///   · manual：直接改写它自己的 `enabled` —— 与过去经 `update` 整份覆盖的效果
///     相同（禁用后引用它的账号回退直连），但少一份「表单少带一个键就丢字段」
///     的风险：这里只碰 `enabled` 与 `updatedAt`；
///   · clash / subscription：改写**本地禁用位** `localDisabled`（理由见模块头）
///     —— `enabled` 是来源侧的镜像值，留给同步写。
///
/// 返回值带上「改动前端口是否开着」与来源：订阅节点禁用时调用方要接着走关闭
/// 流程（内核不给它开监听器，端口要真的收掉），启用时走补建流程。
pub fn set_enabled(id: &str, enabled: bool) -> Result<(Vec<Value>, EnabledChange), String> {
    let _guard = mutation_lock();
    let mut items = read_items();
    let Some(index) = items
        .iter()
        .position(|item| item.get("id").and_then(Value::as_str) == Some(id))
    else {
        return Err(format!("代理「{id}」不存在"));
    };
    // 先读完需要的信息再拿可变借用（同一元素不能同时借两次）
    if !is_supported(&items[index]) {
        return Err("不支持的代理来源".to_string());
    }
    if is_clash_item(&items[index]) && enabled && matches!(items[index].get("enabled"), Some(Value::Bool(false))) {
        return Err("这条在 EasyClash 里是停用的，请到 EasyClash 里打开它".to_string());
    }
    let source = text_of(&items[index], "source");
    let manual = is_manual_item(&items[index]);
    let name = display_name(&items[index], id);
    // 关闭流程的判据：这条现在是不是真开着**本机**监听端口（只有订阅节点有）
    let had_port =
        is_subscription_item(&items[index]) && valid_port(items[index].get("port")).is_some();
    let now = logging::now_ms();
    let Some(object) = items[index].as_object_mut() else {
        return Err("代理条目形状异常".to_string());
    };
    if manual {
        object.insert("enabled".to_string(), Value::Bool(enabled));
    } else if enabled {
        // 开 = 撤掉本地禁用位（键直接删掉：缺键本来就按未禁用算，记录形态也干净）
        object.remove("localDisabled");
    } else {
        object.insert("localDisabled".to_string(), Value::Bool(true));
    }
    object.insert("updatedAt".to_string(), Value::from(now));
    write_items(&items)?;
    logging::log(
        "[Proxies]",
        &format!(
            "{}代理「{name}」",
            if enabled {
                "✅ 启用"
            } else {
                "⏸️ 禁用"
            }
        ),
    );
    let enabled = is_enabled(&items[index]);
    Ok((
        list(),
        EnabledChange {
            name,
            source,
            had_port,
            enabled,
        },
    ))
}

/// 删除条目；返回（最新列表, 被删条目的名称 —— 调用方拼日志/提示用）。
/// Clash 同步来的条目不可删（照 OmniProxy）：去 Clash 里删出口，下次同步自然摘掉。
pub fn remove(id: &str) -> Result<(Vec<Value>, String), String> {
    let snapshot = crate::server::core::clash::clash_snapshot_with(true);
    let _guard = mutation_lock();
    let mut items = read_items();
    let Some(index) = items
        .iter()
        .position(|item| item.get("id").and_then(Value::as_str) == Some(id))
    else {
        return Err(format!("代理「{id}」不存在"));
    };
    if is_subscription_item(&items[index]) {
        return Err(readonly_hint(&items[index]));
    }
    if !is_deletable_with(&items[index], &snapshot) {
        return Err("该代理正在与 EasyClash 同步，不能删除（请到 EasyClash 里删；也可在本页关闭启用）".to_string());
    }
    let removed = items.remove(index);
    write_items(&items)?;
    let name = text_of(&removed, "name");
    logging::log("[Proxies]", &format!("🗑️ 删除代理「{name}」"));
    Ok((list(), name))
}

// ─── EasyClash 同步（全量镜像）─────────────────────────────

/// 同步结果：变更条数 + 失败原因（「Clash 没装」不是错误路径，见 `sync_clash`）
pub struct ClashSyncReport {
    pub changes: usize,
    pub error: Option<String>,
}

struct ClashSyncTarget {
    uid: String,
    name: String,
    port: Option<u16>,
    enabled: bool,
    is_mixed: bool,
}

/// 将 EasyClash 快照对账到代理池条目列表（服务端代理池与桌面端本机代理池共用）：
/// 1. 优先按 `listenerUid`（节点名）精确匹配，并记录最新 `port` —— 节点改端口时账号自动跟随；
/// 2. 未命中的非混合端口条目，再按**同 `port`**匹配已消失的旧 EasyClash 条目并原地迁移，
///    保留原 `id` / `createdAt` / `localDisabled`，仅更新 `listenerUid` / `name` / `enabled`
///    并清空过期的 `lastTest` —— 在 EasyClash 里把端口背后换成更快的节点时，绑在该端口上的账号不会断绑；
/// 3. 删除确实不再存在（或重复）的 EasyClash 条目，其余新增项插入顶部。
pub fn reconcile_clash_items(
    items: &mut Vec<Value>,
    snapshot: &crate::server::core::clash::ClashSnapshot,
    now: i64,
    new_id: impl Fn() -> String,
) -> usize {
    let mut targets = Vec::new();
    if let Some(port) = snapshot.mixed_port {
        targets.push(ClashSyncTarget {
            uid: crate::server::core::clash::CLASH_MIXED_UID.to_string(),
            name: crate::server::core::clash::CLASH_MIXED_NAME.to_string(),
            port: Some(port),
            enabled: true,
            is_mixed: true,
        });
    }
    for listener in &snapshot.listeners {
        targets.push(ClashSyncTarget {
            uid: listener.uid.clone(),
            name: listener.name.clone(),
            port: Some(listener.port),
            enabled: listener.enabled,
            is_mixed: false,
        });
    }

    let mut matched_items = std::collections::HashSet::new();
    let mut matched_targets = std::collections::HashSet::new();
    let mut changes = 0usize;

    // 第一轮：按 listenerUid 精确匹配（保留节点换端口自动跟随的既有语义，同时补齐/更新 port 快照）
    for (target_idx, target) in targets.iter().enumerate() {
        let Some(item_idx) = items.iter().enumerate().position(|(idx, item)| {
            !matched_items.contains(&idx)
                && is_clash_item(item)
                && item.get("listenerUid").and_then(Value::as_str) == Some(target.uid.as_str())
        }) else {
            continue;
        };
        matched_items.insert(item_idx);
        matched_targets.insert(target_idx);
        let current_enabled = !matches!(items[item_idx].get("enabled"), Some(Value::Bool(false)));
        let current_port = valid_port(items[item_idx].get("port"));
        if text_of(&items[item_idx], "name") != target.name
            || current_enabled != target.enabled
            || current_port != target.port
        {
            if let Some(object) = items[item_idx].as_object_mut() {
                object.insert("name".to_string(), json!(target.name));
                object.insert("enabled".to_string(), json!(target.enabled));
                if let Some(port) = target.port {
                    object.insert("port".to_string(), json!(port));
                } else {
                    object.remove("port");
                }
                object.insert("updatedAt".to_string(), json!(now));
            }
            changes += 1;
        }
    }

    // 第二轮：同端口原地迁移（端口未变，仅在 EasyClash 中把该端口指向了新节点）
    for (target_idx, target) in targets.iter().enumerate() {
        if matched_targets.contains(&target_idx) || target.is_mixed {
            continue;
        }
        let Some(target_port) = target.port else {
            continue;
        };
        let Some(item_idx) = items.iter().enumerate().position(|(idx, item)| {
            !matched_items.contains(&idx)
                && is_clash_item(item)
                && item.get("listenerUid").and_then(Value::as_str)
                    != Some(crate::server::core::clash::CLASH_MIXED_UID)
                && valid_port(item.get("port")) == Some(target_port)
        }) else {
            continue;
        };
        matched_items.insert(item_idx);
        matched_targets.insert(target_idx);
        if let Some(object) = items[item_idx].as_object_mut() {
            object.insert("listenerUid".to_string(), json!(target.uid));
            object.insert("name".to_string(), json!(target.name));
            object.insert("port".to_string(), json!(target_port));
            object.insert("enabled".to_string(), json!(target.enabled));
            object.insert("updatedAt".to_string(), json!(now));
            // 出口节点已更换，旧测速里的出口 IP / 耗时不再有效
            object.insert("lastTest".to_string(), Value::Null);
        }
        changes += 1;
    }

    // 清理未命中的旧 Clash 条目与重复项，其它来源的条目原样保留
    let before = items.len();
    let mut kept = Vec::with_capacity(items.len());
    for (idx, item) in items.drain(..).enumerate() {
        if !is_clash_item(&item) || matched_items.contains(&idx) {
            kept.push(item);
        }
    }
    *items = kept;
    changes += before - items.len();

    // 第三轮：仍未命中的新出口插入列表顶部
    for (target_idx, target) in targets.iter().enumerate() {
        if matched_targets.contains(&target_idx) {
            continue;
        }
        let mut entry = json!({
            "id": new_id(),
            "name": target.name,
            "source": "clash",
            "listenerUid": target.uid,
            "enabled": target.enabled,
            "createdAt": now,
            "updatedAt": now,
            "lastTest": Value::Null,
        });
        if let Some(port) = target.port {
            entry["port"] = json!(port);
        }
        items.insert(0, entry);
        changes += 1;
    }

    changes
}

pub fn sync_clash(force: bool) -> ClashSyncReport {
    let snapshot = crate::server::core::clash::clash_snapshot_with(force);
    let _guard = mutation_lock();
    if !snapshot.available {
        return ClashSyncReport {
            changes: 0,
            error: Some(
                snapshot
                    .error
                    .unwrap_or_else(|| crate::server::core::clash::CLASH_UNAVAILABLE.to_string()),
            ),
        };
    }
    let mut items = read_items();
    let now = logging::now_ms();
    let changes = reconcile_clash_items(&mut items, &snapshot, now, new_id);
    if changes > 0 {
        if let Err(error) = write_items(&items) {
            return ClashSyncReport {
                changes: 0,
                error: Some(error),
            };
        }
        logging::log(
            "[Proxies]",
            &format!("🔄 已同步 EasyClash 出口（{changes} 项变更）"),
        );
    }
    ClashSyncReport {
        changes,
        error: None,
    }
}

/// 一次出口测试的结果（字段与 `egress::ConnectivityResult` 对应）。
///
/// 在这里独立一份而不是直接用 egress 的类型：`egress` 反过来经由
/// `core::proxies` 依赖本模块，为了一个「搬字段」的结构把它引进来会让
/// 依赖图绕一圈；两个类型都由 API 层对接，字段少了编译期就会发现。
pub struct TestOutcome {
    pub success: bool,
    pub ip: String,
    pub duration_ms: i64,
    pub error: Option<String>,
}

/// 记下一次连通性测试的结果（前端行内「测试」与弹窗里的测试都走它）。
pub fn record_test(id: &str, result: &TestOutcome) -> Result<Vec<Value>, String> {
    let _guard = mutation_lock();
    let mut items = read_items();
    let Some(index) = items
        .iter()
        .position(|item| item.get("id").and_then(Value::as_str) == Some(id))
    else {
        return Err(format!("代理「{id}」不存在"));
    };
    let Some(object) = items[index].as_object_mut() else {
        return Err("代理条目形状异常".to_string());
    };
    let last_test = json!({
        "success": result.success,
        "ip": result.ip,
        "durationMs": result.duration_ms,
        "at": logging::now_ms(),
        // 成功时也带 null（前端按 success 分支取值，不靠键是否存在）
        "error": result.error,
    });
    object.insert("lastTest".to_string(), last_test);
    write_items(&items)?;
    Ok(list())
}

/// 摘掉**不属于任何现存订阅**的订阅镜像条目，返回清理条数。
///
/// 正常路径下这件事由内核同步做（`sync_subscription_nodes` 按 providerId
/// 摘条目）。但内核同步只有在「内核装好且没被手动关闭」时才会跑：
///   · 内核未安装 —— restart 早退在 `installed()` 上；
///   · 手动关闭内核 —— 变更只落库不重启（见 `sub_kernel::is_manually_halted`）。
/// 这两种状态下删掉订阅，镜像条目就没有任何同步会来收，从此挂在池里变成
/// 「孤儿」：用户明明删了订阅，节点却还在列表上。所以 api 层在变更后**直接**
/// 调这里做一次兜底清理 —— 不依赖内核，读到什么就按什么清。
///
/// `live_provider_ids` 由调用方从订阅存储取（本模块不认识订阅存储，依赖方向
/// 是 subscriptions / sub_kernel → proxy_pool）。只动 subscription 条目：
/// manual / clash 从不被碰。
pub fn prune_orphan_subscription_items(
    live_provider_ids: &std::collections::HashSet<String>,
) -> Result<usize, String> {
    let _guard = mutation_lock();
    let mut items = read_items();
    let before = items.len();
    items.retain(|item| {
        if !is_subscription_item(item) {
            return true;
        }
        item.get("providerId")
            .and_then(Value::as_str)
            .map(|provider_id| live_provider_ids.contains(provider_id))
            .unwrap_or(false) // 没有归属信息的坏行（手工改库）：清掉
    });
    let changes = before - items.len();
    if changes > 0 {
        write_items(&items)?;
    }
    Ok(changes)
}

/// 删除一条订阅节点的**孤儿**条目（所属订阅已不存在）。
///
/// 只服务「手动清理」这一条出路：正常路径下订阅删除 / 禁用后条目会随
/// 同步自动摘掉（见 `sync_subscription_nodes`），孤儿只出现在数据被外部
/// 工具清掉的场景（例如旧版进程误删 `subscriptions` 存储键 —— 实测踩过）：
/// 那时条目归属的订阅已经不存在，任何同步都不会再碰它，界面上需要一条
/// 手动删掉它的路。仍然拒绝 clash 条目与手动条目 —— 它们不属于订阅，
/// 不能借这个入口绕过各自的只读 / 正常写路径。
///
/// **是否孤儿由调用方（api 层）判定**：本模块不认识订阅存储（依赖方向
/// 是 subscriptions/sub_kernel → proxy_pool），只认「source == subscription」
/// 这一个形状约束。
pub fn remove_subscription_orphan(id: &str) -> Result<(Vec<Value>, String), String> {
    let _guard = mutation_lock();
    let mut items = read_items();
    let Some(index) = items
        .iter()
        .position(|item| item.get("id").and_then(Value::as_str) == Some(id))
    else {
        return Err(format!("代理「{id}」不存在"));
    };
    if !is_subscription_item(&items[index]) {
        return Err(readonly_hint(&items[index]));
    }
    let removed = items.remove(index);
    write_items(&items)?;
    let name = text_of(&removed, "name");
    logging::log(
        "[Proxies]",
        &format!("🗑️ 删除订阅节点「{name}」（所属订阅已不存在，手动清理）"),
    );
    Ok((list(), name))
}

// ─── 订阅节点同步（全量镜像，内核拉到订阅后调用）─────────────

/// 一个待镜像的订阅节点（`core::sub_kernel` 在 provider 同步后构造）。
///
/// 定义在**本模块**而不是 sub_kernel：依赖方向是 sub_kernel → proxy_pool
/// （内核把节点写进来），反向会让两个模块成环 —— 订阅条目的端口存在条目
/// 自身里，本模块的解析（`resolve_item`）不需要回查内核。
pub struct SubscriptionNodeTarget {
    /// 订阅 id（与 `core::subscriptions` 条目的 id 一致；同步定位条目用它）
    pub provider_id: String,
    /// 订阅名（条目名的前半段）
    pub sub_name: String,
    /// 节点名（条目名的后半段；同时是内核配置里监听器绑定的出口名）
    pub node: String,
    /// 内核监听端口；**None = 未分配**（lazy listeners：只为账号或服务线路引用的
    /// 节点开监听器，未引用的节点仍镜像进池供浏览选择，端口为空 —— 引用后
    /// 由对账链路触发内核重启补上，见 `api::proxies::reconcile_listeners`）
    pub port: Option<u16>,
}

/// 把订阅节点集合整体镜像进池（与 `sync_clash` 同一套只读镜像语义）：
///
///   · 集合里的节点 upsert（按 `providerId + node` 定位：**已存在的沿用 id**
///     —— 账号按 id 引用池条目，重生成 id 会让引用全部悬空）；
///   · 订阅被删除时摘掉镜像；暂停或暂时无节点时保留 ID 并清端口；
///   · 同一订阅内**本次清单里已不存在**的节点条目也摘掉（见下方 ③）；
///   · manual 与 clash 条目从不被碰。
///
/// 返回变更条数（「已是最新」时为 0）。注意目标集合是**全部启用订阅的全部
/// 节点**：只传一条订阅的节点时，其它订阅的条目会被当作「已消失」摘掉
/// （调用方要传全量 —— sub_kernel 的同步总是构造全量）。
///
/// `referenced_ids` 是被账号 / 服务线路引用的池条目 id：③ 的清理会跳过它们
/// （节点在订阅里没了但账号还挂着 —— 保留条目让用户看见「这条引用失效了」，
/// 比静默删掉、账号侧变成「代理不存在」更容易排查）。
pub fn sync_subscription_nodes(
    targets: &[SubscriptionNodeTarget],
    referenced_ids: &std::collections::HashSet<String>,
) -> Result<usize, String> {
    let _guard = mutation_lock();
    let mut items = read_items();
    // 读取失败时不把全部订阅当成删除：保留池并向上报告错误。
    let stored_providers = crate::server::core::subscriptions::live_ids()?;
    let changes = merge_subscription_nodes(
        &mut items,
        targets,
        referenced_ids,
        &stored_providers,
        logging::now_ms(),
    );
    if changes > 0 {
        write_items(&items)?;
    }
    Ok(changes)
}

fn merge_subscription_nodes(
    items: &mut Vec<Value>,
    targets: &[SubscriptionNodeTarget],
    referenced_ids: &std::collections::HashSet<String>,
    stored_providers: &std::collections::HashSet<String>,
    now: i64,
) -> usize {
    let mut changes = 0usize;

    // ① 目标集合逐条 upsert（沿用已有条目的 id / createdAt / lastTest）
    for target in targets {
        let name = if target.sub_name.is_empty() {
            target.node.clone()
        } else {
            format!("{} · {}", target.sub_name, target.node)
        };
        let existing = items.iter_mut().position(|item| {
            is_subscription_item(item)
                && item.get("providerId").and_then(Value::as_str)
                    == Some(target.provider_id.as_str())
                && item.get("node").and_then(Value::as_str) == Some(target.node.as_str())
        });
        match existing {
            Some(index) => {
                let current_port = valid_port(items[index].get("port"));
                let port_changed = current_port != target.port;
                let name_changed = text_of(&items[index], "name") != name;
                let source_changed = items[index].get("enabled") == Some(&Value::Bool(false));
                if port_changed || name_changed || source_changed {
                    if let Some(object) = items[index].as_object_mut() {
                        object.insert("name".to_string(), Value::String(name));
                        object.insert("enabled".to_string(), Value::Bool(true));
                        // None = 未分配端口（lazy listeners）：写 null 而不是删键，
                        // 前端按 null 显示「未分配」
                        object.insert(
                            "port".to_string(),
                            target
                                .port
                                .map(|port| Value::from(port))
                                .unwrap_or(Value::Null),
                        );
                        object.insert("updatedAt".to_string(), Value::from(now));
                    }
                    changes += 1;
                }
            }
            None => {
                items.insert(
                    0,
                    json!({
                        "id": new_id(),
                        "name": name,
                        "source": "subscription",
                        "providerId": target.provider_id,
                        "node": target.node,
                        "enabled": true,
                        // None = 未分配（lazy listeners，见 SubscriptionNodeTarget.port）
                        "port": target.port.map(|port| Value::from(port)).unwrap_or(Value::Null),
                        "createdAt": now,
                        "updatedAt": now,
                        "lastTest": Value::Null,
                    }),
                );
                changes += 1;
            }
        }
    }

    // 暂停订阅或临时取不到节点时保留池 ID；真正删除按存储中的订阅 ID 判定。
    // 单个节点从清单消失时仅保留仍被引用的条目，并清空已关闭的监听端口。
    let live_providers: std::collections::HashSet<&str> = targets
        .iter()
        .map(|target| target.provider_id.as_str())
        .collect();
    // 本次清单里的 (providerId, node) 全集：③ 用它判断某条目是否还该存在
    let live_nodes: std::collections::HashSet<(&str, &str)> = targets
        .iter()
        .map(|target| (target.provider_id.as_str(), target.node.as_str()))
        .collect();
    let before = items.len();
    items.retain_mut(|item| {
        if !is_subscription_item(item) {
            return true;
        }
        let Some(provider_id) = item.get("providerId").and_then(Value::as_str) else {
            return false; // 没有引用信息的坏行（手工改库），清掉
        };
        if !stored_providers.contains(provider_id) {
            return false; // 用户已删除订阅。
        }
        // ③：订阅还在，但这个节点在最新清单里已经不存在
        let Some(node) = item.get("node").and_then(Value::as_str) else {
            return false; // 缺节点名的坏行，与上面同理
        };
        if live_nodes.contains(&(provider_id, node)) {
            return true;
        }
        // 账号还挂着这条引用：留着，让用户看到「引用失效」而不是让它凭空消失
        let referenced = item
            .get("id")
            .and_then(Value::as_str)
            .map(|id| referenced_ids.contains(id))
            .unwrap_or(false);
        let keep = !live_providers.contains(provider_id) || referenced;
        if keep
            && (item.get("port").is_some_and(|port| !port.is_null())
                || item.get("enabled") != Some(&Value::Bool(false)))
        {
            item["port"] = Value::Null;
            item["enabled"] = Value::Bool(false);
            item["updatedAt"] = json!(now);
            changes += 1;
        }
        keep
    });
    changes += before - items.len();
    changes
}

/// 把**全部订阅镜像条目**的端口清空（删内核时调用，见
/// `sub_kernel` worker 的 Remove 分支）。
///
/// ── 为什么清端口而不是把条目摘掉 ────────────────────────────
/// `sync_subscription_nodes(&[])` 会把订阅镜像整批摘掉，但重装内核后重新镜像
/// 出来的是**新 id**（`new_id()`），账号里存的旧 id 就永久悬空了 —— 用户只是
/// 删了个内核，回头再装上却发现所有引用订阅节点的账号都解析不出来，得逐个重配。
/// 端口置空的语义反而更准：节点还在（订阅还在），只是**这一轮没有监听器**，
/// 与 lazy listeners 的「未分配端口」是同一个状态；重装内核后同步按
/// `providerId + node` 命中同一条，端口原位写回，账号引用自然复活。
///
/// 保留 `lastTest`（历史读数，重启换端口后同样会留存）。返回变更条数。
pub fn unprovision_subscription_nodes() -> Result<usize, String> {
    let _guard = mutation_lock();
    let now = logging::now_ms();
    let mut items = read_items();
    let mut changes = 0usize;
    for item in items.iter_mut() {
        if !is_subscription_item(item) || valid_port(item.get("port")).is_none() {
            continue;
        }
        let Some(object) = item.as_object_mut() else {
            continue;
        };
        object.insert("port".to_string(), Value::Null);
        object.insert("updatedAt".to_string(), Value::from(now));
        changes += 1;
    }
    if changes > 0 {
        write_items(&items)?;
    }
    Ok(changes)
}

/// 被引用的订阅节点键集合（`<订阅id>::<节点名>`，与内核端口注册表的键同一形态）。
///
/// `pool_ids` 是账号与服务线路的池引用合集（`usage::referenced_pool_ids`）。id 不在池里
/// 的引用（条目已被删）查不出节点、自然跳过 —— 那类引用解析时本来就会报「不存在」。
/// 内核的 `allocate_listeners` 用它决定「哪些节点开监听器」（lazy listeners）。
///
/// 以当前订阅开关和节点本地开关筛选候选。订阅刚恢复时，池里的来源状态可能
/// 仍是上次同步留下的 false；分配器还会按当前节点定义确认候选是否存在。
pub fn subscription_node_keys(
    pool_ids: &std::collections::HashSet<&str>,
) -> std::collections::HashSet<String> {
    let enabled_providers = crate::server::core::subscriptions::enabled_provider_inputs()
        .into_iter()
        .map(|provider| provider.id)
        .collect();
    collect_subscription_node_keys(&read_items(), pool_ids, &enabled_providers)
}

fn collect_subscription_node_keys(
    items: &[Value],
    pool_ids: &std::collections::HashSet<&str>,
    enabled_providers: &std::collections::HashSet<String>,
) -> std::collections::HashSet<String> {
    items
        .iter()
        // 来源侧 enabled 是上次同步的镜像：刚恢复订阅时仍是 false。
        // 当前订阅状态 + 本地开关决定是否需要端口，节点是否仍存在由分配器按定义检查。
        .filter(|item| is_subscription_item(item) && !is_locally_disabled(item))
        .filter(|item| {
            item.get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| pool_ids.contains(id))
        })
        .filter_map(|item| {
            let provider_id = item.get("providerId").and_then(Value::as_str)?;
            if !enabled_providers.contains(provider_id) {
                return None;
            }
            let node = item.get("node").and_then(Value::as_str)?;
            Some(format!("{provider_id}::{node}"))
        })
        .collect()
}

/// 对账需要的监听器：账号或服务线路引用中的可用条目。
/// 已从订阅中消失的节点会被同步为 disabled，应跳过以免每次账号保存都触发重启。
/// 订阅恢复本身会请求内核重建，分配器用 subscription_node_keys 接纳尚未同步的镜像。
pub fn listener_node_keys(
    pool_ids: &std::collections::HashSet<&str>,
) -> std::collections::HashSet<String> {
    collect_listener_node_keys(&read_items(), pool_ids)
}

fn collect_listener_node_keys(
    items: &[Value],
    pool_ids: &std::collections::HashSet<&str>,
) -> std::collections::HashSet<String> {
    items
        .iter()
        .filter(|item| is_subscription_item(item) && is_enabled(item))
        .filter(|item| {
            item.get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| pool_ids.contains(id))
        })
        .filter_map(|item| {
            let provider_id = item.get("providerId").and_then(Value::as_str)?;
            let node = item.get("node").and_then(Value::as_str)?;
            Some(format!("{provider_id}::{node}"))
        })
        .collect()
}

/// 测试目标（`api::proxies::pool_test` 读它）：条目的展示名与订阅节点的定位
/// 信息（manual / clash 条目的 `provider_id` / `node` 为空串 —— 它们不走内核）。
pub struct TestTarget {
    /// 条目展示名（测试结果与日志里标「测的是谁」）
    pub name: String,
    /// manual | clash | subscription
    pub source: String,
    /// 订阅 id（订阅节点定位内核里的节点用）
    pub provider_id: String,
    /// 节点名（同上）
    pub node: String,
}

/// 找一条池条目作为测试目标（不存在报错）。
pub fn test_target(id: &str) -> Result<TestTarget, String> {
    let Some(item) = find_raw(id) else {
        return Err(format!("代理「{id}」不存在或已被删除"));
    };
    Ok(TestTarget {
        name: display_name(&item, id),
        source: text_of(&item, "source"),
        provider_id: text_of(&item, "providerId"),
        node: text_of(&item, "node"),
    })
}

/// 这条订阅条目现在**需要监听器却没有端口**吗（启用后要不要补建的判据）。
///
/// 判据与 `listener_node_keys` 完全同口径（账号或服务线路引用，禁用中的不算），
/// 只是限定到一条：订阅条目已启用、端口还空着，并且在 `referenced` 引用合集里。
///
/// 订阅恢复时的暂存禁用状态由恢复操作自己的内核重建处理。
pub fn needs_listener(id: &str, referenced: &std::collections::HashSet<&str>) -> bool {
    let Some(item) = find_raw(id) else {
        return false;
    };
    if !is_subscription_item(&item) || !is_enabled(&item) {
        return false;
    }
    if valid_port(item.get("port")).is_some() {
        return false;
    }
    referenced.contains(id)
}

/// 列出池里订阅节点的**端口状态**（`{providerId, node, port}`，`port` 为
/// null 表示未分配）。
///
/// 对账链路（`api::proxies::reconcile_listeners`）的读入口：拿它和「该开
/// 监听器的节点集合」（`listener_node_keys`）比对 —— 该开却没端口的要补建，
/// 端口还挂着却不该开的要回收。来源不可用的条目不会进入 wanted 集合。
pub fn subscription_entries_with_ports() -> Vec<(String, String, Option<u16>)> {
    read_items()
        .iter()
        .filter(|item| is_subscription_item(item))
        .filter_map(|item| {
            let provider_id = item.get("providerId").and_then(Value::as_str)?.to_string();
            let node = item.get("node").and_then(Value::as_str)?.to_string();
            let port = valid_port(item.get("port"));
            Some((provider_id, node, port))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::core::clash::{ClashListener, ClashSnapshot, CLASH_MIXED_UID, CLASH_UNAVAILABLE};

    fn clash_snapshot(available: bool, mixed_port: Option<u16>, listeners: Vec<ClashListener>) -> ClashSnapshot {
        ClashSnapshot {
            available,
            dir: available.then(|| "/tmp/easyclash".to_string()),
            mixed_port,
            socks_port: None,
            http_port: None,
            listeners,
            current_profile_uid: None,
            error: (!available).then(|| CLASH_UNAVAILABLE.to_string()),
        }
    }

    fn manual_item(id: &str) -> Value {
        json!({
            "id": id,
            "name": "Manual",
            "source": "manual",
            "protocol": "http",
            "host": "127.0.0.1",
            "port": 7890,
            "enabled": true,
        })
    }

    fn clash_item(id: &str, uid: &str, enabled: bool) -> Value {
        json!({
            "id": id,
            "name": format!("Clash-{uid}"),
            "source": "clash",
            "listenerUid": uid,
            "enabled": enabled,
        })
    }


    #[test]
    fn manual_proxy_preserves_chain_flag_and_exact_credentials() {
        let normalized = normalize_item(&json!({"name":"Chain", "host":"[::1]", "port":8080,
            "username":" user ", "password":" pass ", "nonDirect":true}), None).unwrap();
        assert_eq!(normalized["host"], "::1");
        assert_eq!(normalized["username"], " user ");
        assert_eq!(normalized["password"], " pass ");
        let resolved = resolve_item(&normalized).unwrap();
        let resolved = resolved.resolved().unwrap();
        assert!(resolved.non_direct);
        let input = json!({"name":"Edited", "host":"127.0.0.1", "port":8081});
        assert_eq!(normalize_item(&input, Some(&normalized)).unwrap()["nonDirect"], true);
        assert!(normalize_item(&json!({"name":"Invalid", "host":"https://example.com", "port":8080}), None).is_err());
    }

    #[test]
    fn detached_clash_is_deletable_and_subscription_remains_managed() {
        let snapshot = crate::server::core::clash::ClashSnapshot {
            available: false, dir: None, mixed_port: None, socks_port: None, http_port: None,
            listeners: Vec::new(), current_profile_uid: None, error: None,
        };
        assert!(is_deletable_with(&json!({"source":"manual"}), &snapshot));
        assert!(is_deletable_with(&json!({"source":"clash", "listenerUid":"gone"}), &snapshot));
        assert!(!is_deletable_with(&json!({"source":"subscription"}), &snapshot));
    }

    #[test]
    fn supported_sources_keep_subscription_and_legacy_manual() {
        for source in [
            Value::Null,
            json!(""),
            json!("manual"),
            json!("custom"),
            json!("clash"),
            json!("subscription"),
        ] {
            assert!(is_enabled(&json!({"source": source})), "{source}");
        }
        for source in [json!("unknown"), json!(42)] {
            let item = json!({"source": source, "host": "127.0.0.1", "port": 8080});
            assert!(!is_enabled(&item));
            assert!(matches!(
                resolve_item(&item),
                Some(ProxyResolution::Failed(_))
            ));
        }
        assert!(!is_enabled(
            &json!({"source": "subscription", "localDisabled": true})
        ));
        assert!(!is_enabled(
            &json!({"source": "subscription", "enabled": false})
        ));
    }

    #[test]
    fn manual_input_rejects_unknown_or_mirrored_sources() {
        for source in ["unknown", "subscription", "clash"] {
            assert!(normalize_item(
                &json!({"name":"test", "source":source, "host":"127.0.0.1", "port":8080}),
                None
            )
            .is_err());
        }
    }

    #[test]
    fn subscription_requires_valid_listener_port() {
        for port in [json!(null), json!(0), json!(65536), json!(-1), json!(1.5)] {
            assert!(matches!(
                resolve_item(&json!({"source":"subscription", "port":port})),
                Some(ProxyResolution::Failed(_))
            ));
        }
        assert!(matches!(
            resolve_item(&json!({"source":"subscription", "port":19101})),
            Some(ProxyResolution::Resolved(_))
        ));
    }
    #[test]
    fn pausing_and_resuming_subscription_preserves_pool_references() {
        let mut items = vec![
            json!({"id":"px-stable","source":"subscription","providerId":"sub","node":"node","name":"Sub · node","enabled":true,"port":19101,"localDisabled":true}),
        ];
        let stored = std::collections::HashSet::from(["sub".to_string()]);
        let referenced = std::collections::HashSet::from(["px-stable".to_string()]);
        merge_subscription_nodes(&mut items, &[], &referenced, &stored, 1);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["id"], "px-stable");
        assert_eq!(items[0]["port"], Value::Null);
        assert_eq!(items[0]["enabled"], false);
        let targets = vec![SubscriptionNodeTarget {
            provider_id: "sub".into(),
            sub_name: "Sub".into(),
            node: "node".into(),
            port: Some(19101),
        }];
        merge_subscription_nodes(&mut items, &targets, &referenced, &stored, 2);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["id"], "px-stable");
        assert_eq!(items[0]["port"], 19101);
        assert_eq!(items[0]["enabled"], true);
        assert_eq!(items[0]["localDisabled"], true);
    }

    #[test]
    fn removed_referenced_node_loses_its_stale_listener_port() {
        let mut items = vec![
            json!({"id":"px-old","source":"subscription","providerId":"sub","node":"old","port":19101}),
        ];
        let stored = std::collections::HashSet::from(["sub".to_string()]);
        let referenced = std::collections::HashSet::from(["px-old".to_string()]);
        let targets = vec![SubscriptionNodeTarget {
            provider_id: "sub".into(),
            sub_name: "Sub".into(),
            node: "new".into(),
            port: None,
        }];
        merge_subscription_nodes(&mut items, &targets, &referenced, &stored, 1);
        let old = items.iter().find(|item| item["id"] == "px-old").unwrap();
        assert_eq!(old["port"], Value::Null);
        merge_subscription_nodes(
            &mut items,
            &[],
            &referenced,
            &std::collections::HashSet::new(),
            2,
        );
        assert!(
            items.is_empty(),
            "explicitly deleted subscriptions should remove their mirrors"
        );
    }

    #[test]
    fn resumed_subscription_requests_listener_before_the_next_pool_sync() {
        let items = vec![
            json!({"id":"px-stable","source":"subscription","providerId":"sub","node":"node","enabled":false,"port":null}),
        ];
        let referenced = std::collections::HashSet::from(["px-stable"]);
        let enabled = std::collections::HashSet::from(["sub".to_string()]);
        assert!(
            collect_subscription_node_keys(&items, &referenced, &enabled).contains("sub::node")
        );
        assert!(
            collect_listener_node_keys(&items, &referenced).is_empty(),
            "missing nodes must not trigger repeated reconciliation restarts"
        );
        assert!(collect_subscription_node_keys(
            &items,
            &referenced,
            &std::collections::HashSet::new()
        )
        .is_empty());
        let mut disabled = items;
        disabled[0]["localDisabled"] = json!(true);
        assert!(collect_subscription_node_keys(&disabled, &referenced, &enabled).is_empty());
    }

    fn listener(name: &str, port: u16, enabled: bool) -> ClashListener {
        ClashListener {
            uid: name.to_string(),
            name: name.to_string(),
            proxy: name.to_string(),
            port,
            profile_uid: None,
            enabled,
        }
    }

    #[test]
    fn reconcile_migrates_swapped_node_on_same_port_in_place() {
        let mut items = vec![
            manual_item("px_manual"),
            json!({
                "id": "px_tw13",
                "name": "🇹🇼 台湾13",
                "source": "clash",
                "listenerUid": "🇹🇼 台湾13",
                "port": 18001,
                "enabled": true,
                "localDisabled": true,
                "createdAt": 100,
                "updatedAt": 100,
                "lastTest": { "success": true, "ip": "143.246.48.28" },
            }),
            json!({
                "id": "px_tw05",
                "name": "🇹🇼 台湾05",
                "source": "clash",
                "listenerUid": "🇹🇼 台湾05",
                "port": 18002,
                "enabled": true,
                "createdAt": 100,
                "updatedAt": 100,
                "lastTest": { "success": true, "ip": "143.246.48.20" },
            }),
        ];
        let snap = clash_snapshot(
            true,
            None,
            vec![
                listener("🇹🇼 台湾12", 18001, true),
                listener("🇹🇼 台湾05", 18002, true),
            ],
        );
        let counter = std::cell::Cell::new(0);
        let changes = reconcile_clash_items(&mut items, &snap, 200, || {
            let n = counter.get() + 1;
            counter.set(n);
            format!("px_new_{n}")
        });

        assert_eq!(changes, 1);
        assert_eq!(counter.get(), 0, "must reuse existing id instead of creating a new one");
        assert_eq!(items.len(), 3);
        let migrated = items.iter().find(|it| it["id"] == "px_tw13").unwrap();
        assert_eq!(migrated["listenerUid"], "🇹🇼 台湾12");
        assert_eq!(migrated["name"], "🇹🇼 台湾12");
        assert_eq!(migrated["port"], 18001);
        assert_eq!(migrated["createdAt"], 100);
        assert_eq!(migrated["updatedAt"], 200);
        assert_eq!(migrated["localDisabled"], true);
        assert!(migrated["lastTest"].is_null(), "stale exit IP test should be cleared");

        let untouched = items.iter().find(|it| it["id"] == "px_tw05").unwrap();
        assert_eq!(untouched["lastTest"]["ip"], "143.246.48.20");
    }

    #[test]
    fn reconcile_keeps_uid_when_node_changes_port_and_does_not_hijack_old_port() {
        let mut items = vec![json!({
            "id": "px_tw13",
            "name": "🇹🇼 台湾13",
            "source": "clash",
            "listenerUid": "🇹🇼 台湾13",
            "port": 18001,
            "enabled": true,
            "createdAt": 100,
            "updatedAt": 100,
            "lastTest": { "success": true, "ip": "143.246.48.28" },
        })];
        // 台湾13 moved from 18001 -> 18009, and 台湾12 took over 18001
        let snap = clash_snapshot(
            true,
            None,
            vec![
                listener("🇹🇼 台湾13", 18009, true),
                listener("🇹🇼 台湾12", 18001, true),
            ],
        );
        let changes = reconcile_clash_items(&mut items, &snap, 300, || "px_new".to_string());
        assert_eq!(changes, 2);
        let moved = items.iter().find(|it| it["id"] == "px_tw13").unwrap();
        assert_eq!(moved["listenerUid"], "🇹🇼 台湾13");
        assert_eq!(moved["port"], 18009);
        assert_eq!(moved["lastTest"]["ip"], "143.246.48.28");

        let created = items.iter().find(|it| it["id"] == "px_new").unwrap();
        assert_eq!(created["listenerUid"], "🇹🇼 台湾12");
        assert_eq!(created["port"], 18001);
    }

    #[test]
    fn reconcile_does_not_migrate_across_different_ports_or_mixed_port() {
        let mut items = vec![
            json!({
                "id": "px_mixed",
                "name": "EasyClash 混合端口",
                "source": "clash",
                "listenerUid": CLASH_MIXED_UID,
                "port": 7897,
                "enabled": true,
                "createdAt": 100,
                "updatedAt": 100,
                "lastTest": Value::Null,
            }),
            json!({
                "id": "px_tw13",
                "name": "🇹🇼 台湾13",
                "source": "clash",
                "listenerUid": "🇹🇼 台湾13",
                "port": 18001,
                "enabled": true,
                "createdAt": 100,
                "updatedAt": 100,
                "lastTest": Value::Null,
            }),
        ];
        // Mixed port removed, 台湾13 (18001) removed, new node on 18009 and another on 7897
        let snap = clash_snapshot(
            true,
            None,
            vec![
                listener("🇹🇼 台湾12", 18009, true),
                listener("🇹🇼 台湾08", 7897, true),
            ],
        );
        let counter = std::cell::Cell::new(0);
        let changes = reconcile_clash_items(&mut items, &snap, 400, || {
            let n = counter.get() + 1;
            counter.set(n);
            format!("px_new_{n}")
        });
        assert_eq!(changes, 4);
        assert!(items.iter().all(|it| it["id"] != "px_tw13" && it["id"] != "px_mixed"));
        assert_eq!(items.len(), 2);
    }

    #[test]
    fn reconcile_backfills_port_on_legacy_item_and_then_supports_in_place_swap() {
        // Legacy item created before `port` was stored on clash pool entries
        let mut items = vec![clash_item("px_legacy", "🇹🇼 台湾14", true)];
        let snap1 = clash_snapshot(true, Some(7897), vec![listener("🇹🇼 台湾14", 18004, true)]);
        let c1 = reconcile_clash_items(&mut items, &snap1, 500, || "px_mixed".to_string());
        assert_eq!(c1, 2); // backfilled port on px_legacy + inserted __mixed__
        let legacy = items.iter().find(|it| it["id"] == "px_legacy").unwrap();
        assert_eq!(legacy["port"], 18004);

        // Second sync with same snapshot must be a no-op
        let c2 = reconcile_clash_items(&mut items, &snap1, 600, || "px_unused".to_string());
        assert_eq!(c2, 0);

        // Now swap 18004 from 台湾14 -> 台湾08: must preserve px_legacy!
        let snap2 = clash_snapshot(true, Some(7897), vec![listener("🇹🇼 台湾08", 18004, true)]);
        let c3 = reconcile_clash_items(&mut items, &snap2, 700, || "px_unused".to_string());
        assert_eq!(c3, 1);
        let migrated = items.iter().find(|it| it["id"] == "px_legacy").unwrap();
        assert_eq!(migrated["listenerUid"], "🇹🇼 台湾08");
        assert_eq!(migrated["name"], "🇹🇼 台湾08");
        assert_eq!(migrated["port"], 18004);
    }
}
