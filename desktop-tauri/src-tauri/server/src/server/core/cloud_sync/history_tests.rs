use super::*;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use axum::{body::Body, extract::State, http::{Method, StatusCode, Uri}, response::Response, Router};
use serde_json::json;

const ROOT: &str = "/agent2api-sync/v1/default";

#[derive(Default)]
struct Tree {
    files: BTreeMap<String, Vec<u8>>,
    directories: BTreeSet<String>,
    requests: Vec<(Method, String)>,
    failures: BTreeMap<String, usize>,
    delays: BTreeMap<String, usize>,
    ambiguous: BTreeSet<String>,
    raw_listings: BTreeMap<String, String>,
}

struct DavFixture {
    tree: Arc<Mutex<Tree>>,
    task: tokio::task::JoinHandle<()>,
    transport: Transport,
}

impl Drop for DavFixture {
    fn drop(&mut self) { self.task.abort(); }
}

impl DavFixture {
    async fn new() -> Self {
        let tree = Arc::new(Mutex::new(Tree::default()));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let router = Router::new().fallback(dav_request).with_state(tree.clone());
        let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap(); });
        Self { tree, task, transport: Transport::WebDav {
            base_url: format!("http://{address}"), auth: None,
            segments: vec!["agent2api-sync".into(), "v1".into(), "default".into()],
            user_agent: String::new(),
        } }
    }

    fn directory(&self, path: &str) {
        self.tree.lock().unwrap().directories.insert(format!("{ROOT}/{path}"));
    }

    fn file(&self, path: &str, bytes: Vec<u8>) {
        self.tree.lock().unwrap().files.insert(format!("{ROOT}/{path}"), bytes);
    }

    fn generation(&self, date: &str, generation: &str) -> String {
        let path = format!("history/{date}/{generation}");
        self.directory(&format!("history/{date}"));
        self.directory(&path);
        path
    }

    fn owned_generation(&self, date: &str, generation: &str) -> String {
        let path = self.generation(date, generation);
        self.file(&format!("{path}/snapshot.json"), vec![1]);
        self.file(&format!("{path}/account.key.enc"), vec![2]);
        self.file(&format!("{path}/manifest.json"), serde_json::to_vec(&owned_manifest(None)).unwrap());
        path
    }

    fn exists(&self, path: &str) -> bool {
        let tree = self.tree.lock().unwrap();
        tree.files.contains_key(&format!("{ROOT}/{path}")) || tree.directories.contains(&format!("{ROOT}/{path}"))
    }

    fn requests(&self, method: Method, path: &str) -> usize {
        self.tree.lock().unwrap().requests.iter().filter(|(m, p)| *m == method && p == &format!("{ROOT}/{path}")).count()
    }

    fn fail_propfind(&self, path: &str, count: usize) {
        self.tree.lock().unwrap().failures.insert(format!("{ROOT}/{path}"), count);
    }

    fn delay_propfind(&self, path: &str) {
        self.tree.lock().unwrap().delays.insert(format!("{ROOT}/{path}"), 1);
    }

    fn s3_transport(&self) -> Transport {
        let Transport::WebDav { base_url, .. } = &self.transport else { unreachable!() };
        Transport::S3 { credentials: s3::S3Credentials {
            access_key_id: "fixture".into(), secret_access_key: "fixture".into(),
            region: "fixture".into(), bucket: "bucket".into(), endpoint: base_url.clone(),
            url_style: s3::URL_STYLE_PATH.into(), user_agent: String::new(),
        }, prefix: ROOT.trim_start_matches('/').into() }
    }
}

fn response(status: StatusCode, body: impl Into<Body>) -> Response {
    Response::builder().status(status).header("Content-Type", "application/xml").body(body.into()).unwrap()
}

async fn dav_request(State(tree): State<Arc<Mutex<Tree>>>, method: Method, uri: Uri) -> Response {
    let path = uri.path().strip_prefix("/bucket/").map(|path| format!("/{path}")).unwrap_or_else(|| uri.path().to_string());
    let path = path.trim_end_matches('/').to_string();
    let delay = {
        let mut tree = tree.lock().unwrap();
        tree.requests.push((method.clone(), path.clone()));
        method.as_str() == "PROPFIND" && tree.delays.get_mut(&path).is_some_and(|left| {
            if *left == 0 { false } else { *left -= 1; true }
        })
    };
    if delay { tokio::time::sleep(std::time::Duration::from_secs(31)).await; }
    let mut tree = tree.lock().unwrap();
    if method == Method::GET && uri.query().is_some_and(|query| query.contains("list-type=2")) {
        let query: BTreeMap<_, _> = url::form_urlencoded::parse(uri.query().unwrap().as_bytes()).into_owned().collect();
        let prefix = query.get("prefix").unwrap();
        let keys = tree.files.keys().map(|key| key.trim_start_matches('/')).filter(|key| key.starts_with(prefix))
            .map(|key| format!("<Contents><Key>{key}</Key></Contents>")).collect::<String>();
        return response(StatusCode::OK, format!("<ListBucketResult><IsTruncated>false</IsTruncated>{keys}</ListBucketResult>"));
    }
    if method.as_str() == "PROPFIND" {
        if let Some(xml) = tree.raw_listings.get(&path) { return response(StatusCode::MULTI_STATUS, xml.clone()); }
        if let Some(left) = tree.failures.get_mut(&path) {
            if *left > 0 { *left -= 1; return response(StatusCode::SERVICE_UNAVAILABLE, "temporary outage"); }
        }
        let prefix = format!("{path}/");
        let mut children = BTreeMap::new();
        for directory in &tree.directories {
            if let Some(rest) = directory.strip_prefix(&prefix) {
                if let Some(name) = rest.split('/').next().filter(|name| !name.is_empty()) {
                    children.insert(format!("{prefix}{name}/"), true);
                }
            }
        }
        for file in tree.files.keys() {
            if let Some(rest) = file.strip_prefix(&prefix) {
                if let Some((name, _)) = rest.split_once('/') { children.insert(format!("{prefix}{name}/"), true); }
                else { children.insert(file.clone(), false); }
            }
        }
        if !tree.directories.contains(&path) && children.is_empty() { return response(StatusCode::NOT_FOUND, ""); }
        let ambiguous = tree.ambiguous.contains(&path);
        let mut entries = vec![(prefix.clone(), true)];
        entries.extend(children);
        let xml = entries.into_iter().map(|(href, directory)| {
            let status = if ambiguous && href != prefix { "403 Forbidden" } else { "200 OK" };
            format!("<d:response><d:href>{href}</d:href><d:propstat><d:prop><d:resourcetype>{}</d:resourcetype></d:prop><d:status>HTTP/1.1 {status}</d:status></d:propstat></d:response>", if directory { "<d:collection/>" } else { "" })
        }).collect::<String>();
        return response(StatusCode::MULTI_STATUS, format!(r#"<?xml version="1.0"?><d:multistatus xmlns:d="DAV:">{xml}</d:multistatus>"#));
    }
    if method == Method::GET {
        return match tree.files.get(&path) {
            Some(bytes) => response(StatusCode::OK, bytes.clone()),
            None => response(StatusCode::NOT_FOUND, ""),
        };
    }
    if method == Method::DELETE {
        let prefix = format!("{path}/");
        tree.files.retain(|name, _| name != &path && !name.starts_with(&prefix));
        tree.directories.retain(|name| name != &path && !name.starts_with(&prefix));
        return response(StatusCode::NO_CONTENT, "");
    }
    response(StatusCode::METHOD_NOT_ALLOWED, "")
}

fn owned_manifest(generation: Option<&str>) -> manifest::SyncManifest {
    let prefix = generation.map(|value| format!("{value}/")).unwrap_or_default();
    serde_json::from_value(json!({
        "format": manifest::PROTOCOL_FORMAT, "version": manifest::PROTOCOL_VERSION,
        "appVersion": "fixture", "schemaVersion": 1, "createdAt": "2026-12-16T01:00:00Z", "snapshotId": "fixture",
        "artifacts": {
            format!("{prefix}snapshot.json"): {"size": 1, "sha256": "a".repeat(64)},
            format!("{prefix}account.key.enc"): {"size": 1, "sha256": "b".repeat(64)},
        }
    })).unwrap()
}

fn now() -> i64 {
    chrono::DateTime::parse_from_rfc3339("2026-12-16T09:00:00+08:00").unwrap().timestamp_millis()
}

#[test]
fn only_protocol_files_and_immutable_generation_paths_can_be_deleted() {
    assert!(owned_history_artifact("snapshot.json"));
    assert!(owned_history_artifact(&format!("{}/snapshot.json", "a".repeat(64))));
    for name in ["../snapshot.json", "snapshot.json/data.txt", "notes", "manifest.json", "day/snapshot.json", "a/account.key.enc/extra"] {
        assert!(!owned_history_artifact(name));
    }
}

#[tokio::test]
async fn empty_generations_and_dates_disappear_and_are_not_rescanned() {
    let dav = DavFixture::new().await;
    let generation = dav.generation("2026-12-01", &"a".repeat(64));
    dav.transport.prune_history(now()).await.unwrap();
    assert!(!dav.exists(&generation), "empty generation directory remains");
    assert!(!dav.exists("history/2026-12-01"), "empty date directory remains");
    let before = dav.requests(Method::from_bytes(b"PROPFIND").unwrap(), &generation);
    dav.transport.prune_history(now()).await.unwrap();
    assert_eq!(dav.requests(Method::from_bytes(b"PROPFIND").unwrap(), &generation), before);
}

#[tokio::test]
async fn owned_expired_generation_reuses_listing_and_removes_collection() {
    let dav = DavFixture::new().await;
    let generation = dav.owned_generation("2026-12-01", &"a".repeat(64));
    dav.transport.prune_history(now()).await.unwrap();
    assert!(!dav.exists(&generation), "owned files were deleted but their collection remains");
    assert!(dav.requests(Method::from_bytes(b"PROPFIND").unwrap(), &generation) <= 2, "parent is relisted for each artifact");
}

#[tokio::test]
async fn referenced_retained_generation_is_not_traversed_or_deleted() {
    let dav = DavFixture::new().await;
    let id = "b".repeat(64);
    let generation = dav.owned_generation("2026-12-16", &id);
    dav.file("history/2026-12-16/manifest.json", serde_json::to_vec(&owned_manifest(Some(&id))).unwrap());
    dav.transport.prune_history(now()).await.unwrap();
    assert!(dav.exists(&format!("{generation}/snapshot.json")));
    assert_eq!(dav.requests(Method::from_bytes(b"PROPFIND").unwrap(), &generation), 0);
}

#[tokio::test]
async fn foreign_files_and_artifact_named_collections_survive() {
    let dav = DavFixture::new().await;
    let generation = dav.owned_generation("2026-12-01", &"a".repeat(64));
    dav.file(&format!("{generation}/notes.txt"), b"foreign".to_vec());
    let nested = dav.generation("2026-12-01", &"b".repeat(64));
    dav.file(&format!("{nested}/manifest.json"), serde_json::to_vec(&owned_manifest(None)).unwrap());
    dav.directory(&format!("{nested}/snapshot.json"));
    dav.file(&format!("{nested}/snapshot.json/private.txt"), b"foreign".to_vec());
    dav.transport.prune_history(now()).await.unwrap();
    assert!(dav.exists(&format!("{generation}/notes.txt")));
    assert!(dav.exists(&format!("{nested}/snapshot.json/private.txt")));
    assert!(dav.exists("history/2026-12-01"));
}

#[tokio::test]
async fn malformed_and_foreign_markers_are_preserved() {
    let dav = DavFixture::new().await;
    let generation = dav.generation("2026-12-01", &"a".repeat(64));
    dav.file(&format!("{generation}/manifest.json"), b"not json".to_vec());
    dav.file(&format!("{generation}/snapshot.json"), b"keep".to_vec());
    dav.directory("history/notes");
    dav.file("history/notes/private.txt", b"keep".to_vec());
    dav.transport.prune_history(now()).await.unwrap();
    assert!(dav.exists(&format!("{generation}/snapshot.json")));
    assert!(dav.exists("history/notes/private.txt"));
}

#[tokio::test]
async fn transient_propfind_failure_retries_and_cleanup_completes() {
    let dav = DavFixture::new().await;
    let generation = dav.generation("2026-12-01", &"a".repeat(64));
    dav.fail_propfind(&generation, 1);
    dav.transport.prune_history(now()).await.unwrap();
    assert!(!dav.exists(&generation));
    assert!(dav.requests(Method::from_bytes(b"PROPFIND").unwrap(), &generation) >= 2);
}

#[tokio::test]
async fn transient_propfind_timeout_retries_and_cleanup_completes() {
    let dav = DavFixture::new().await;
    let generation = dav.generation("2026-12-01", &"a".repeat(64));
    dav.delay_propfind(&generation);
    tokio::time::timeout(std::time::Duration::from_secs(40), dav.transport.prune_history(now())).await.unwrap().unwrap();
    assert!(!dav.exists(&generation));
    assert!(dav.requests(Method::from_bytes(b"PROPFIND").unwrap(), &generation) >= 2);
}

#[tokio::test]
async fn persistent_propfind_failure_is_bounded_and_deletes_nothing() {
    let dav = DavFixture::new().await;
    let generation = dav.owned_generation("2026-12-01", &"a".repeat(64));
    dav.fail_propfind(&generation, 20);
    assert!(dav.transport.prune_history(now()).await.is_err());
    assert!(dav.exists(&format!("{generation}/snapshot.json")));
    assert_eq!(dav.requests(Method::from_bytes(b"PROPFIND").unwrap(), &generation), 3);
    assert_eq!(dav.requests(Method::DELETE, &generation), 0);
}

#[tokio::test]
async fn ambiguous_child_properties_never_authorize_empty_directory_deletion() {
    let dav = DavFixture::new().await;
    let generation = dav.generation("2026-12-01", &"a".repeat(64));
    dav.file(&format!("{generation}/notes.txt"), b"keep".to_vec());
    dav.tree.lock().unwrap().ambiguous.insert(format!("{ROOT}/{generation}"));
    assert!(dav.transport.prune_history(now()).await.is_err(), "partial listing was mistaken for an empty collection");
    assert!(dav.exists(&format!("{generation}/notes.txt")));
    assert_eq!(dav.requests(Method::DELETE, &generation), 0);
}

#[tokio::test]
async fn review_incomplete_xml_never_authorizes_empty_directory_deletion() {
    let bodies = [
        "<d:multistatus xmlns:d=\"DAV:\"><d:response><d:href>{path}/notes.txt</d:href>",
        "<d:multistatus xmlns:d=\"DAV:\"><d:response><d:href>{path}/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response><d:response><d:href>{path}/notes.txt</d:href></d:multistatus>",
        "<d:multistatus xmlns:d=\"DAV:\"><d:response/></d:multistatus>",
        "<d:multistatus xmlns:d=\"DAV:\"/>",
    ];
    for body in bodies {
        let dav = DavFixture::new().await;
        let generation = dav.generation("2026-12-01", &"a".repeat(64));
        dav.file(&format!("{generation}/notes.txt"), b"keep".to_vec());
        let path = format!("{ROOT}/{generation}");
        dav.tree.lock().unwrap().raw_listings.insert(path.clone(), body.replace("{path}", &path));
        assert!(dav.transport.prune_history(now()).await.is_err(), "incomplete XML was accepted");
        assert!(dav.exists(&format!("{generation}/notes.txt")));
        assert_eq!(dav.requests(Method::DELETE, &generation), 0);
    }
}

#[tokio::test]
async fn review_s3_exact_manifest_and_same_named_prefix_preserve_referenced_generation() {
    let dav = DavFixture::new().await;
    let id = "b".repeat(64);
    let generation = dav.owned_generation("2026-12-16", &id);
    dav.file("history/2026-12-16/manifest.json", serde_json::to_vec(&owned_manifest(Some(&id))).unwrap());
    dav.file("history/2026-12-16/manifest.json/notes.txt", b"foreign".to_vec());
    dav.s3_transport().prune_history(now()).await.unwrap();
    assert!(dav.exists(&format!("{generation}/snapshot.json")), "referenced S3 artifact was deleted");
    assert!(dav.exists(&format!("{generation}/manifest.json")));
    assert!(dav.exists("history/2026-12-16/manifest.json/notes.txt"));
}
