# Cloud History Cleanup Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [x]`) syntax for tracking.

**Goal:** Stop repeated history scans and WebDAV cleanup timeout warnings while preserving recoverable backups.

**Architecture:** Keep the existing transport and protocol. Reuse directory entries, delete only verified regular protocol files, remove only verified empty collections, and retry transient listing failures with a bounded policy.

**Tech Stack:** Rust, Tokio, reqwest, Axum HTTP fixtures; existing isolated Node cloud-sync integration tests.

**Spec:** `docs/superpowers/specs/2026-12-15-cloud-history-cleanup-design.md`

## Global Constraints

- Preserve seven calendar days, immutable generation pointers, protocol version, and S3 behavior.
- Preserve foreign files, directories named like artifacts, and retained referenced generations.
- Use temporary test data and loopback ports; never launch tests against the default data directory or port 3065.
- Preserve existing user changes and deployed source/version; no public release, push, tag, or version change.

## Review Focus

- An empty expired generation must be removed and no longer revisited on the next cleanup.
- A retained committed generation or foreign child must survive.
- A transient PROPFIND failure must retry; persistent failure must stop safely.
- A partial or ambiguous listing must never authorize collection deletion.
- S3 virtual directories and failed manifest commits must retain their existing semantics.

## Task 1: Reproduce and repair transport cleanup

**Files:** `desktop-tauri/src-tauri/server/src/server/core/cloud_sync/{transport.rs,webdav.rs,history_tests.rs}`.

- [x] Run the existing isolated cloud-sync Rust tests as a baseline.
- [x] Add real HTTP regression fixtures for empty collections, ownership, retained generations, repeated listing counts, transient failures, and persistent/ambiguous listing failures.
- [x] Run the new tests and confirm they fail for the observed cleanup behavior.
- [x] Reuse listings in `remove_history_artifacts` and `prune_history`, remove verified empty collections, and add bounded PROPFIND retries.
- [x] Run all cloud-sync Rust tests and the existing WebDAV/S3 daily integration regressions.

## Task 2: Build and verify the private server repair

- [x] Export the deployed source commit `2b61980c5eb0a457dcd3fa643c3147bd5cd1b63d` and apply only the repair.
- [x] Compile and smoke-test the Linux server in an isolated builder.
- [x] Review the final patch and test evidence.
- [x] Back up current container configuration and relevant metadata, deploy the private repair with rollback available, and verify health plus normal synchronization.
- [x] Resolve the existing empty-directory backlog within the authorized history scope, preserving all files and nonempty directories.
- [x] Verify cleanup makes progress, upload remains successful, and repeated scans no longer recur; close the conversation todo only when verified.

## Validation

- Cloud-sync Cargo suite: 54 passed, 0 failed.
- Focused transport regression harness: 36 passed, 0 failed.
- Built-binary daily HTTP regressions: WebDAV 16 passed and S3 16 passed.
- Independent review found no remaining blocking issues after incomplete-XML and S3 exact-object/prefix regressions were reproduced and repaired.
- Private deployment verified successful automatic upload and seven retained calendar dates, with no empty history leaves or history cleanup timeout warning during verification.
