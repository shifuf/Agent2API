# Magpie 账号与渠道冻结 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 匹配用户参考的添加账号布局和逐 Key 命名，并提供可见的路由冻结查看/解除。

**Architecture:** 保留账号/路由存储与 React 组件库，加性扩展 Key 元数据；抽取稳定行草稿模型，冻结只消费真实 RouteHealth，不复用其它冷却表。

**Tech Stack:** Rust/Axum/SQLite，React/TypeScript/Vite，Node 与 Chromium 测试。

**Spec:** ../specs/2026-12-03-magpie-accounts-and-route-freeze.md

## Global Constraints

- 版本 3.6.0-beta.1；保留既有权限、倍率、代理、路由和明确模型选择。
- 新增 API 不泄漏明文 Key；手动解除不重放旧请求。
- 独立任务只编辑分配文件；主任务控制构建和发布。

## Review Focus

- 空行/重复 Key 与名称、启停不能错配。
- 追加不重置已有账号名称、启停、分组和模型。
- 异步获取模型不覆盖新输入，不自动选中。
- 冻结解除使旧租约失效；限定组/成员且权限严格。
- 390/800/1440px 都可操作，所有设置入口可到达。

### Task 1: Key 名称与启停的真实存储

Files: core/account_store/custom_accounts/key_groups.rs 与相关存储测试；新增 HTTP 回归脚本。
- [x] 先写原接口兼容、逐 Key 元数据、重复/长度校验、已有账号保持的失败测试并执行 RED。
- [x] 加性实现元数据解析、事务写入、脱敏投影。
- [x] 执行 GREEN 与自审，交主任务审核。

### Task 2: 冻结管理后端和路由入口

Files: core/upstream/route_health.rs，upstream服务公开管理接口，api/routing_health.rs/注册；ui-islands 路由冻结组件和 routing-page.tsx。
- [x] 写真实失败两次、列表、单条解除、旧代次和受限 Key 拒绝测试并 RED。
- [x] 实现范围明确的管理 API 与可见管理入口/倒计时/解除。
- [x] GREEN，保持原阈值与重试机制，自审。

### Task 3: Magpie 表单和 Key 行

Files: channel-key-groups.tsx，新行草稿辅助，add-custom-provider.tsx，add-account-modal.tsx，相关CSS/测试。
- [x] 对参考 Magpie 固定提交及截图记录差异；写逐行草稿/多行粘贴/重排测试 RED。
- [x] 实现完整紧凑表单和逐行名称、Key、启停/移除，保留分组与模型操作。
- [x] 桌面/手机构建；真实浏览器创建/追加/编辑/模型/冻结管理回归，检查截图。

### Task 4: 复审与交付

- [x] 独立复审全部变更和敏感权限；修复发现并完成针对性验证。
- [ ] 同步来源记录；明确本次版本与日志并按已有授权/仓库约束推进 GitHub 与服务器。
- [ ] 固定产物与当前数据备份，公开资源/健康/配置验收；记录实际部署方式和局限。

### 追加实际缺陷

- [x] 修复账号列表刷新调用已移除的 renderModels，真实保存后刷新回归通过。
- [x] 修复默认503候选等待失败账号冷却，健康后继优先尝试。
- [x] 首内容超时和空响应共用请求换号预算及完整失败候选集合，保留明确停止与 exact 账号重发。
- [x] 最终源码全量回归及正式双架构构建；两架构真实启动、QuickJS 和候选故障切换通过，AMD64 完整视觉回归通过。
- [ ] 最终提交对应的双架构 OCI 独立校验及原始签名插件镜像验收。
- [ ] 稳定部署后清理旧构建及备份，保留最新版与其恢复备份。
