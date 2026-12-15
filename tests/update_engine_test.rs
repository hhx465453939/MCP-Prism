//! M4 自更新引擎测试（CHG-20261215 / ADR-6 / AC-7）。
//!
//! 全部使用本地 `TcpListener` mock HTTP server 与临时目录，**不依赖外网**；
//! 不修改进程环境变量（通过 `UpdateOptions` 显式注入 feed / 镜像 / 目标 / 二进制路径），
//! 因此测试可并行运行且互不污染。

use std::{
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use mcp_prism::update::{
    GITHUB_REPO, ReleaseCheck, RestartMode, UpdateApplyResult, UpdateManager, UpdateOptions,
    UpdateStatus, apply_update, asset_name, build_http_client, check_release, download_first_success,
    is_newer, mirror_candidate_urls, parse_semver, parse_sha256sums, rollback_update, sha256_hex,
    spawn_passive_checker,
};

// ---------------------------------------------------------------------------
// 测试基础设施
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct MockResponse {
    status: u16,
    reason: &'static str,
    content_type: &'static str,
    body: Vec<u8>,
}

impl MockResponse {
    fn ok(body: impl Into<Vec<u8>>, content_type: &'static str) -> Self {
        Self {
            status: 200,
            reason: "OK",
            content_type,
            body: body.into(),
        }
    }

    fn text(body: impl Into<String>) -> Self {
        Self::ok(body.into().into_bytes(), "text/plain; charset=utf-8")
    }

    fn json(body: impl Into<String>) -> Self {
        Self::ok(body.into().into_bytes(), "application/json")
    }

    fn bytes(body: Vec<u8>) -> Self {
        Self::ok(body, "application/octet-stream")
    }

    fn status(status: u16, reason: &'static str) -> Self {
        Self {
            status,
            reason,
            content_type: "text/plain; charset=utf-8",
            body: Vec::new(),
        }
    }
}

struct MockServer {
    addr: SocketAddr,
    hits: Arc<Mutex<Vec<String>>>,
}

impl MockServer {
    /// 启动一个最小 HTTP/1.1 mock server；handler 接收 `(base_url, request_path)`。
    async fn start(handler: impl Fn(&str, &str) -> MockResponse + Send + Sync + 'static) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock server");
        let addr = listener.local_addr().expect("mock server addr");
        let base_url = format!("http://{addr}");
        let handler = Arc::new(handler);
        let hits: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let hits_for_task = hits.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _peer)) = listener.accept().await else {
                    break;
                };
                let handler = handler.clone();
                let hits = hits_for_task.clone();
                let base_url = base_url.clone();
                tokio::spawn(async move {
                    use tokio::io::{AsyncReadExt, AsyncWriteExt};

                    let mut request = Vec::new();
                    let mut buffer = [0u8; 4096];
                    loop {
                        let Ok(read) = stream.read(&mut buffer).await else {
                            return;
                        };
                        if read == 0 {
                            break;
                        }
                        request.extend_from_slice(&buffer[..read]);
                        if request.windows(4).any(|window| window == b"\r\n\r\n")
                            || request.len() > 64 * 1024
                        {
                            break;
                        }
                    }
                    let text = String::from_utf8_lossy(&request);
                    let Some(first_line) = text.lines().next() else {
                        return;
                    };
                    let mut parts = first_line.split_whitespace();
                    let method = parts.next().unwrap_or("");
                    let target = parts.next().unwrap_or("/");
                    if let Ok(mut guard) = hits.lock() {
                        guard.push(format!("{method} {target}"));
                    }
                    let response = handler(&base_url, target);
                    let header = format!(
                        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        response.status,
                        response.reason,
                        response.content_type,
                        response.body.len()
                    );
                    let _ = stream.write_all(header.as_bytes()).await;
                    let _ = stream.write_all(&response.body).await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        Self { addr, hits }
    }

    fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn hits(&self) -> Vec<String> {
        self.hits.lock().map(|guard| guard.clone()).unwrap_or_default()
    }
}

struct TestDir {
    path: PathBuf,
}

impl TestDir {
    fn new(label: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let sequence = COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "mcp-prism-update-test-{label}-{}-{nanos}-{sequence}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("create test dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn appended(path: &Path, suffix: &str) -> PathBuf {
    let mut raw = path.as_os_str().to_os_string();
    raw.push(suffix);
    PathBuf::from(raw)
}

fn options_for(
    feed_url: String,
    binary_path: PathBuf,
    current_version: &str,
    target: &str,
) -> UpdateOptions {
    UpdateOptions {
        feed_url,
        mirrors: Vec::new(),
        target: target.to_string(),
        binary_path,
        current_version: current_version.to_string(),
        proxy: None,
        restart_service: "mcp-prism.service".to_string(),
        restart_mode: RestartMode::None,
        dry_run: false,
        auto_update: false,
        disabled: false,
    }
}

fn release_feed(tag: &str, body: &str, assets: &[(&str, String)]) -> String {
    let assets_json: Vec<serde_json::Value> = assets
        .iter()
        .map(|(name, url)| {
            serde_json::json!({
                "name": name,
                "browser_download_url": url,
            })
        })
        .collect();
    serde_json::json!({
        "tag_name": tag,
        "body": body,
        "assets": assets_json,
    })
    .to_string()
}

fn build_tar_gz(dir: &Path, inner_name: &str, payload: &[u8]) -> Vec<u8> {
    let stage = dir.join("stage-tar");
    let _ = fs::remove_dir_all(&stage);
    fs::create_dir_all(&stage).expect("create tar stage");
    fs::write(stage.join(inner_name), payload).expect("write staged binary");
    let archive = dir.join("archive.tar.gz");
    let status = Command::new("tar")
        .arg("-czf")
        .arg(&archive)
        .arg("-C")
        .arg(&stage)
        .arg(inner_name)
        .status()
        .expect("spawn tar");
    assert!(status.success(), "tar -czf failed");
    fs::read(&archive).expect("read tar.gz")
}

#[cfg(windows)]
fn build_zip(dir: &Path, inner_name: &str, payload: &[u8]) -> Vec<u8> {
    let stage = dir.join("stage-zip");
    let _ = fs::remove_dir_all(&stage);
    fs::create_dir_all(&stage).expect("create zip stage");
    fs::write(stage.join(inner_name), payload).expect("write staged binary");
    let archive = dir.join("archive.zip");
    let status = Command::new("tar")
        .arg("-a")
        .arg("-cf")
        .arg(&archive)
        .arg("-C")
        .arg(&stage)
        .arg(inner_name)
        .status()
        .expect("spawn tar");
    assert!(status.success(), "tar zip failed");
    fs::read(&archive).expect("read zip")
}

fn release_assets_for_direct(base: &str, filename: &str, _sha256: &str) -> Vec<(String, String)> {
    vec![
        ("SHA256SUMS".to_string(), format!("{base}/assets/SHA256SUMS")),
        (filename.to_string(), format!("{base}/assets/{filename}")),
    ]
}

// ---------------------------------------------------------------------------
// SemVer / 清单 / 镜像候选
// ---------------------------------------------------------------------------

#[test]
fn test_semver_boundaries_and_prerelease() {
    assert!(is_newer("0.2.1", "0.2.0"));
    assert!(!is_newer("0.2.0", "0.2.0"));
    assert!(!is_newer("0.2.0", "0.2.1"));
    assert!(is_newer("0.2.10", "0.2.9"));
    assert!(!is_newer("0.2.9", "0.2.10"));
    assert!(is_newer("v0.2.1", "v0.2.0"));
    assert!(is_newer("1.0.0", "0.9.9"));

    // 正式版 > 同核心 pre-release；pre-release 按 semver 规则排序。
    assert!(is_newer("1.0.0", "1.0.0-rc.1"));
    assert!(!is_newer("1.0.0-rc.1", "1.0.0"));
    assert!(!is_newer("1.0.0-alpha", "1.0.0-alpha.1"));
    assert!(is_newer("1.0.0-alpha.1", "1.0.0-alpha"));
    assert!(!is_newer("1.0.0-alpha.1", "1.0.0-alpha.beta"));
    assert!(is_newer("1.0.0-alpha.beta", "1.0.0-alpha.1"));
    assert!(!is_newer("1.0.0-alpha.beta", "1.0.0-beta"));
    assert!(is_newer("1.0.0-beta", "1.0.0-alpha.beta"));
    assert!(is_newer("1.0.0-beta.2", "1.0.0-beta"));
    assert!(is_newer("1.0.0-beta.11", "1.0.0-beta.2"));
    assert!(is_newer("1.0.0-rc.1", "1.0.0-beta.11"));
    assert!(is_newer("0.2.1-rc.2", "0.2.1-rc.1"));
    assert!(!is_newer("0.2.1-rc.1", "0.2.1-rc.2"));

    // build metadata 不参与优先级比较。
    assert!(!is_newer("1.0.0+build.2", "1.0.0+build.1"));
    assert!(!is_newer("1.0.0+build.1", "1.0.0+build.2"));
    assert!(is_newer("1.0.1+meta", "1.0.0+meta"));

    assert!(parse_semver("v1.2.3-rc.1+build.5").is_some());
    assert!(parse_semver("0.2.0").is_some());
    assert!(parse_semver("not-a-version").is_none());
    assert!(parse_semver("1.2").is_none());
    assert!(parse_semver("").is_none());
    // 非法版本不触发更新。
    assert!(!is_newer("bogus", "0.2.0"));
    assert!(!is_newer("0.2.1", "bogus"));
}

#[test]
fn test_parse_sha256sums_formats() {
    let upper_hash = "B".repeat(64);
    let lower_hash = "a".repeat(64);
    let filename = "mcp-prism-v0.2.1-x86_64-unknown-linux-gnu.tar.gz";
    let text = format!(
        "# comment line\n{upper_hash} *archive.zip\n{lower_hash}  {filename}\nmalformed line without hash\n"
    );
    let sums = parse_sha256sums(&text);
    assert_eq!(sums.len(), 2);
    assert_eq!(
        sums.get(filename).map(String::as_str),
        Some(lower_hash.as_str())
    );
    let expected_upper = upper_hash.to_ascii_lowercase();
    assert_eq!(
        sums.get("archive.zip").map(String::as_str),
        Some(expected_upper.as_str())
    );
}

#[test]
fn test_mirror_candidate_urls_order() {
    let filename = asset_name("0.2.1", "x86_64-unknown-linux-gnu");
    let url = format!("https://github.com/{GITHUB_REPO}/releases/download/v0.2.1/{filename}");
    let mirrors = vec![
        "https://ghfast.top".to_string(),
        "https://hk.gh-proxy.com/".to_string(),
    ];
    let candidates = mirror_candidate_urls(&url, &mirrors);
    assert_eq!(
        candidates,
        vec![
            format!("https://ghfast.top/{url}"),
            format!("https://hk.gh-proxy.com/{url}"),
            url.clone(),
        ]
    );
    // 非 GitHub URL 不做镜像改写。
    let direct = "http://127.0.0.1:1234/asset";
    assert_eq!(
        mirror_candidate_urls(direct, &mirrors),
        vec![direct.to_string()]
    );
    // 无镜像时直接走原始 URL。
    assert_eq!(mirror_candidate_urls(&url, &[]), vec![url]);
}

#[test]
fn test_asset_name_standard() {
    assert_eq!(
        asset_name("0.2.1", "x86_64-unknown-linux-gnu"),
        "mcp-prism-v0.2.1-x86_64-unknown-linux-gnu.tar.gz"
    );
    assert_eq!(
        asset_name("v0.2.1", "aarch64-unknown-linux-gnu"),
        "mcp-prism-v0.2.1-aarch64-unknown-linux-gnu.tar.gz"
    );
    assert_eq!(
        asset_name("0.2.1", "aarch64-apple-darwin"),
        "mcp-prism-v0.2.1-aarch64-apple-darwin.tar.gz"
    );
    assert_eq!(
        asset_name("0.2.1", "x86_64-pc-windows-msvc"),
        "mcp-prism-v0.2.1-x86_64-pc-windows-msvc.zip"
    );
}

// ---------------------------------------------------------------------------
// SPEC 用例 1：检测到新 semver 并选中平台资产
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_check_update_detects_newer_semver_and_selects_platform_asset() {
    let target = "x86_64-unknown-linux-gnu";
    let filename = asset_name("0.2.1", target);
    assert_eq!(filename, "mcp-prism-v0.2.1-x86_64-unknown-linux-gnu.tar.gz");
    let sha256 = "0".repeat(64);
    let dir = TestDir::new("check");
    let expected_filename = filename.clone();
    let expected_sha = sha256.clone();
    let server = MockServer::start(move |base, path| match path {
        "/feed" => {
            let assets = [
                ("SHA256SUMS", format!("{base}/assets/SHA256SUMS")),
                (
                    "mcp-prism-v0.2.1-aarch64-unknown-linux-gnu.tar.gz",
                    format!("{base}/assets/wrong-arch.tar.gz"),
                ),
                (
                    expected_filename.as_str(),
                    format!("{base}/assets/{expected_filename}"),
                ),
            ];
            MockResponse::json(release_feed(
                "v0.2.1",
                "Release notes for 0.2.1",
                &assets,
            ))
        }
        "/assets/SHA256SUMS" => {
            MockResponse::text(format!("{expected_sha}  {expected_filename}\n"))
        }
        _ => MockResponse::status(404, "Not Found"),
    })
    .await;

    let binary = dir.path().join("bin").join("mcp-prism");
    let options = options_for(
        format!("{}/feed", server.base_url()),
        binary,
        "0.2.0",
        target,
    );
    let check: ReleaseCheck = check_release(&options).await.expect("check should succeed");
    assert!(check.status.update_available);
    assert_eq!(check.status.current_version, "0.2.0");
    assert_eq!(check.status.latest_version.as_deref(), Some("0.2.1"));
    assert_eq!(
        check.status.release_notes.as_deref(),
        Some("Release notes for 0.2.1")
    );
    assert!(check
        .status
        .release_url
        .as_deref()
        .is_some_and(|url| url.ends_with("/releases/tag/v0.2.1")));
    assert!(check.status.checked_at.is_some());
    assert!(check.status.last_error.is_none());
    assert!(!check.status.can_rollback);
    assert_eq!(check.target, target);
    assert_eq!(check.asset_name.as_deref(), Some(filename.as_str()));
    let expected_download = format!("{}/assets/{filename}", server.base_url());
    assert_eq!(check.download_url.as_deref(), Some(expected_download.as_str()));
    assert_eq!(check.sha256.as_deref(), Some(sha256.as_str()));
}

#[tokio::test]
async fn test_check_update_reports_up_to_date_for_same_version() {
    let target = "x86_64-unknown-linux-gnu";
    let filename = asset_name("0.2.0", target);
    let dir = TestDir::new("same-version");
    let expected_filename = filename.clone();
    let server = MockServer::start(move |base, path| match path {
        "/feed" => MockResponse::json(release_feed(
            "v0.2.0",
            "current release",
            &[(
                expected_filename.as_str(),
                format!("{base}/assets/{expected_filename}"),
            )],
        )),
        _ => MockResponse::status(404, "Not Found"),
    })
    .await;
    let options = options_for(
        format!("{}/feed", server.base_url()),
        dir.path().join("mcp-prism"),
        "0.2.0",
        target,
    );
    let check = check_release(&options).await.expect("check should succeed");
    assert!(!check.status.update_available);
    assert_eq!(check.status.latest_version.as_deref(), Some("0.2.0"));
    assert!(check.sha256.is_none()); // 无 SHA256SUMS / latest.json 时校验来源缺失
}

// ---------------------------------------------------------------------------
// SPEC 用例 2：主下载失败时镜像回退成功
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_mirror_fallback_succeeds_when_primary_github_fails() {
    let target = "x86_64-unknown-linux-gnu";
    let filename = asset_name("0.2.1", target);
    let dir = TestDir::new("mirror-fallback");
    let old = b"old-binary-v0.2.0".to_vec();
    let new = b"new-binary-v0.2.1-from-mirror".to_vec();
    let archive = build_tar_gz(dir.path(), "mcp-prism", &new);
    let sha256 = sha256_hex(&archive);
    let github_asset =
        format!("https://github.com/{GITHUB_REPO}/releases/download/v0.2.1/{filename}");

    let feed_filename = filename.clone();
    let feed_sha = sha256.clone();
    let archive_payload = archive.clone();
    let server = MockServer::start(move |base, path| {
        if path == "/feed" {
            return MockResponse::json(release_feed(
                "v0.2.1",
                "mirror release notes",
                &[
                    ("SHA256SUMS", format!("{base}/files/SHA256SUMS")),
                    (feed_filename.as_str(), github_asset.clone()),
                ],
            ));
        }
        if path == "/files/SHA256SUMS" {
            return MockResponse::text(format!("{feed_sha}  {feed_filename}\n"));
        }
        // 第一个候选（模拟主 GitHub / 首选镜像）返回 503。
        if path.starts_with("/primary/") {
            return MockResponse::status(503, "Service Unavailable");
        }
        // 第二个候选（备用镜像）成功；路径形如 /mirror/https://github.com/.../<filename>。
        if path.starts_with("/mirror/") && path.ends_with(&feed_filename) {
            return MockResponse::bytes(archive_payload.clone());
        }
        MockResponse::status(404, "Not Found")
    })
    .await;

    let binary = dir.path().join("bin").join("mcp-prism");
    fs::create_dir_all(binary.parent().expect("binary parent")).expect("create bin dir");
    fs::write(&binary, &old).expect("write old binary");

    let base = server.base_url();
    let mut options = options_for(format!("{base}/feed"), binary.clone(), "0.2.0", target);
    options.mirrors = vec![format!("{base}/primary"), format!("{base}/mirror")];

    let result = apply_update(&options, false)
        .await
        .expect("mirror fallback should succeed");
    assert!(result.ok);
    assert_eq!(result.from, "0.2.0");
    assert_eq!(result.to, "0.2.1");
    assert!(!result.restarting);
    assert_eq!(fs::read(&binary).expect("read binary"), new);
    assert_eq!(fs::read(appended(&binary, ".prev")).expect("read prev"), old);

    let hits = server.hits();
    let primary_index = hits
        .iter()
        .position(|hit| hit.contains("/primary/https://github.com/"))
        .expect("primary candidate should be attempted first");
    let mirror_index = hits
        .iter()
        .position(|hit| hit.contains("/mirror/https://github.com/") && hit.ends_with(&filename))
        .expect("mirror candidate should be attempted");
    assert!(primary_index < mirror_index, "hits: {hits:?}");
    assert!(
        hits.iter().all(|hit| hit == "GET /feed"
            || hit == "GET /files/SHA256SUMS"
            || hit.contains("/primary/")
            || hit.contains("/mirror/")),
        "original GitHub URL must not be reached when mirror succeeds: {hits:?}"
    );
    assert_eq!(hits.len(), 4, "unexpected extra requests: {hits:?}");
}

// ---------------------------------------------------------------------------
// SPEC 用例 3：SHA-256 不匹配时严格拒绝且不触碰现有二进制
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_sha256_mismatch_aborts_without_touching_binary() {
    let target = "x86_64-unknown-linux-gnu";
    let filename = asset_name("0.2.1", target);
    let dir = TestDir::new("sha-mismatch");
    let old = b"old-binary-v0.2.0-untouched".to_vec();
    let new = b"new-binary-v0.2.1".to_vec();
    let archive = build_tar_gz(dir.path(), "mcp-prism", &new);
    let wrong_sha = sha256_hex(b"corrupted-checksum-source");
    assert_ne!(wrong_sha, sha256_hex(&archive));

    let feed_filename = filename.clone();
    let feed_wrong_sha = wrong_sha.clone();
    let archive_payload = archive.clone();
    let server = MockServer::start(move |base, path| {
        if path == "/feed" {
            let assets = release_assets_for_direct(base, &feed_filename, &feed_wrong_sha);
            let assets: Vec<(&str, String)> = assets
                .iter()
                .map(|(name, url)| (name.as_str(), url.clone()))
                .collect();
            return MockResponse::json(release_feed("v0.2.1", "notes", &assets));
        }
        if path == "/assets/SHA256SUMS" {
            return MockResponse::text(format!("{feed_wrong_sha}  {feed_filename}\n"));
        }
        if path == format!("/assets/{feed_filename}") {
            return MockResponse::bytes(archive_payload.clone());
        }
        MockResponse::status(404, "Not Found")
    })
    .await;

    let binary = dir.path().join("bin").join("mcp-prism");
    fs::create_dir_all(binary.parent().expect("binary parent")).expect("create bin dir");
    fs::write(&binary, &old).expect("write old binary");
    let options = options_for(
        format!("{}/feed", server.base_url()),
        binary.clone(),
        "0.2.0",
        target,
    );

    let error = apply_update(&options, false)
        .await
        .expect_err("checksum mismatch must abort");
    assert!(
        error.to_string().contains("sha256 mismatch"),
        "unexpected error: {error}"
    );
    assert_eq!(fs::read(&binary).expect("read binary"), old);
    assert!(
        !appended(&binary, ".prev").exists(),
        ".prev must not be created"
    );
    assert!(
        !appended(&binary, ".download").exists(),
        "corrupted download must be deleted"
    );
    assert!(
        !appended(&binary, ".new").exists(),
        ".new must not be left behind"
    );
    let hits = server.hits();
    assert!(hits.iter().any(|hit| hit.contains("SHA256SUMS")));
    assert!(hits.iter().any(|hit| hit.contains(&filename)));
}

// ---------------------------------------------------------------------------
// SPEC 用例 4：原子 apply 生成 .prev 备份，rollback 恢复原始字节
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_atomic_apply_creates_prev_backup_and_rollback_restores() {
    let target = "x86_64-unknown-linux-gnu";
    let filename = asset_name("0.2.1", target);
    let dir = TestDir::new("atomic-rollback");
    let old = b"old-binary-v0.2.0-exact-bytes".to_vec();
    let new = b"new-binary-v0.2.1-exact-bytes".to_vec();
    let archive = build_tar_gz(dir.path(), "mcp-prism", &new);
    let sha256 = sha256_hex(&archive);

    let feed_filename = filename.clone();
    let feed_sha = sha256.clone();
    let archive_payload = archive.clone();
    let server = MockServer::start(move |base, path| {
        if path == "/feed" {
            let assets = release_assets_for_direct(base, &feed_filename, &feed_sha);
            let assets: Vec<(&str, String)> = assets
                .iter()
                .map(|(name, url)| (name.as_str(), url.clone()))
                .collect();
            return MockResponse::json(release_feed("v0.2.1", "notes", &assets));
        }
        if path == "/assets/SHA256SUMS" {
            return MockResponse::text(format!("{feed_sha}  {feed_filename}\n"));
        }
        if path == format!("/assets/{feed_filename}") {
            return MockResponse::bytes(archive_payload.clone());
        }
        MockResponse::status(404, "Not Found")
    })
    .await;

    let binary = dir.path().join("bin").join("mcp-prism");
    fs::create_dir_all(binary.parent().expect("binary parent")).expect("create bin dir");
    fs::write(&binary, &old).expect("write old binary");
    let options = options_for(
        format!("{}/feed", server.base_url()),
        binary.clone(),
        "0.2.0",
        target,
    );

    let applied: UpdateApplyResult = apply_update(&options, false)
        .await
        .expect("atomic apply should succeed");
    assert!(applied.ok);
    assert_eq!(applied.from, "0.2.0");
    assert_eq!(applied.to, "0.2.1");
    assert!(!applied.restarting);
    assert!(
        applied.message.contains("updated mcp-prism"),
        "{}",
        applied.message
    );
    assert_eq!(fs::read(&binary).expect("read binary"), new);
    assert_eq!(
        fs::read(appended(&binary, ".prev")).expect("read prev"),
        old,
        ".prev must contain previous binary bytes"
    );
    assert!(!appended(&binary, ".download").exists());
    assert!(!appended(&binary, ".new").exists());

    let rolled: UpdateApplyResult = rollback_update(&options)
        .await
        .expect("rollback should succeed");
    assert!(rolled.ok);
    assert_eq!(rolled.from, "0.2.0");
    assert_eq!(rolled.to, "previous");
    assert!(!rolled.restarting);
    assert_eq!(
        fs::read(&binary).expect("read binary"),
        old,
        "rollback must restore exact original bytes"
    );
    assert!(!appended(&binary, ".prev").exists());
    assert!(!appended(&binary, ".rollback").exists());
}

// ---------------------------------------------------------------------------
// 补充用例：latest.json 优先、强制重装、缺校验和、无 .prev 回滚、被动状态缓存
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_latest_json_takes_priority_over_sha256sums() {
    let target = "x86_64-unknown-linux-gnu";
    let filename = asset_name("0.2.1", target);
    let dir = TestDir::new("latest-json");
    let old = b"old-binary".to_vec();
    let new = b"new-binary-from-manifest".to_vec();
    let archive = build_tar_gz(dir.path(), "mcp-prism", &new);
    let correct_sha = sha256_hex(&archive);
    let wrong_sha = "f".repeat(64);

    let feed_filename = filename.clone();
    let feed_correct_sha = correct_sha.clone();
    let feed_wrong_sha = wrong_sha.clone();
    let archive_payload = archive.clone();
    let archive_len = archive.len();
    let server = MockServer::start(move |base, path| {
        if path == "/feed" {
            return MockResponse::json(release_feed(
                "v0.2.1",
                "release body notes (manifest should win)",
                &[
                    ("latest.json", format!("{base}/assets/latest.json")),
                    ("SHA256SUMS", format!("{base}/assets/SHA256SUMS")),
                    (
                        feed_filename.as_str(),
                        format!("{base}/assets/{feed_filename}"),
                    ),
                ],
            ));
        }
        if path == "/assets/latest.json" {
            let mut assets = serde_json::Map::new();
            assets.insert(
                target.to_string(),
                serde_json::json!({
                    "filename": feed_filename.clone(),
                    "url": format!("{base}/assets/{feed_filename}"),
                    "sha256": feed_correct_sha.clone(),
                    "size": archive_len,
                }),
            );
            let manifest = serde_json::json!({
                "version": "0.2.1",
                "notes": "manifest release notes",
                "released_at": "2026-12-15T00:00:00Z",
                "assets": assets,
            });
            return MockResponse::json(manifest.to_string());
        }
        if path == "/assets/SHA256SUMS" {
            // 故意写错；若实现错误地优先 SHA256SUMS，apply 会失败。
            return MockResponse::text(format!("{feed_wrong_sha}  {feed_filename}\n"));
        }
        if path == format!("/assets/{feed_filename}") {
            return MockResponse::bytes(archive_payload.clone());
        }
        MockResponse::status(404, "Not Found")
    })
    .await;

    let binary = dir.path().join("bin").join("mcp-prism");
    fs::create_dir_all(binary.parent().expect("binary parent")).expect("create bin dir");
    fs::write(&binary, &old).expect("write old binary");
    let options = options_for(
        format!("{}/feed", server.base_url()),
        binary.clone(),
        "0.2.0",
        target,
    );

    let check = check_release(&options).await.expect("check should succeed");
    assert_eq!(
        check.status.release_notes.as_deref(),
        Some("manifest release notes")
    );
    assert_eq!(check.sha256.as_deref(), Some(correct_sha.as_str()));
    let expected_download = format!("{}/assets/{filename}", server.base_url());
    assert_eq!(
        check.download_url.as_deref(),
        Some(expected_download.as_str())
    );

    let applied = apply_update(&options, false)
        .await
        .expect("apply via latest.json should succeed");
    assert!(applied.ok);
    assert_eq!(fs::read(&binary).expect("read binary"), new);
    assert_eq!(fs::read(appended(&binary, ".prev")).expect("read prev"), old);
}

#[tokio::test]
async fn test_apply_same_version_requires_force() {
    let target = "x86_64-unknown-linux-gnu";
    let filename = asset_name("0.2.0", target);
    let dir = TestDir::new("force-reinstall");
    let old = b"old-binary".to_vec();
    let new = b"reinstalled-binary".to_vec();
    let archive = build_tar_gz(dir.path(), "mcp-prism", &new);
    let sha256 = sha256_hex(&archive);

    let feed_filename = filename.clone();
    let feed_sha = sha256.clone();
    let archive_payload = archive.clone();
    let server = MockServer::start(move |base, path| {
        if path == "/feed" {
            let assets = release_assets_for_direct(base, &feed_filename, &feed_sha);
            let assets: Vec<(&str, String)> = assets
                .iter()
                .map(|(name, url)| (name.as_str(), url.clone()))
                .collect();
            return MockResponse::json(release_feed("v0.2.0", "same version", &assets));
        }
        if path == "/assets/SHA256SUMS" {
            return MockResponse::text(format!("{feed_sha}  {feed_filename}\n"));
        }
        if path == format!("/assets/{feed_filename}") {
            return MockResponse::bytes(archive_payload.clone());
        }
        MockResponse::status(404, "Not Found")
    })
    .await;

    let binary = dir.path().join("bin").join("mcp-prism");
    fs::create_dir_all(binary.parent().expect("binary parent")).expect("create bin dir");
    fs::write(&binary, &old).expect("write old binary");
    let options = options_for(
        format!("{}/feed", server.base_url()),
        binary.clone(),
        "0.2.0",
        target,
    );

    let skipped = apply_update(&options, false)
        .await
        .expect("same version without force is a no-op, not an error");
    assert!(!skipped.ok);
    assert!(
        skipped.message.contains("already up to date"),
        "{}",
        skipped.message
    );
    assert_eq!(fs::read(&binary).expect("read binary"), old);
    assert!(!appended(&binary, ".prev").exists());

    let forced = apply_update(&options, true)
        .await
        .expect("force reinstall should succeed");
    assert!(forced.ok);
    assert!(
        forced.message.contains("reinstalled"),
        "{}",
        forced.message
    );
    assert_eq!(fs::read(&binary).expect("read binary"), new);
    assert_eq!(fs::read(appended(&binary, ".prev")).expect("read prev"), old);
}

#[tokio::test]
async fn test_missing_checksum_aborts_without_touching_binary() {
    let target = "x86_64-unknown-linux-gnu";
    let filename = asset_name("0.2.1", target);
    let dir = TestDir::new("no-checksum");
    let old = b"old-binary".to_vec();
    let new = b"new-binary".to_vec();
    let archive = build_tar_gz(dir.path(), "mcp-prism", &new);

    let feed_filename = filename.clone();
    let archive_payload = archive.clone();
    let server = MockServer::start(move |base, path| {
        if path == "/feed" {
            return MockResponse::json(release_feed(
                "v0.2.1",
                "no checksums published",
                &[(
                    feed_filename.as_str(),
                    format!("{base}/assets/{feed_filename}"),
                )],
            ));
        }
        if path == format!("/assets/{feed_filename}") {
            return MockResponse::bytes(archive_payload.clone());
        }
        MockResponse::status(404, "Not Found")
    })
    .await;

    let binary = dir.path().join("bin").join("mcp-prism");
    fs::create_dir_all(binary.parent().expect("binary parent")).expect("create bin dir");
    fs::write(&binary, &old).expect("write old binary");
    let options = options_for(
        format!("{}/feed", server.base_url()),
        binary.clone(),
        "0.2.0",
        target,
    );

    let check = check_release(&options).await.expect("check should still succeed");
    assert!(check.status.update_available);
    assert!(check.sha256.is_none());

    let error = apply_update(&options, false)
        .await
        .expect_err("missing checksum must abort");
    assert!(
        error.to_string().contains("no checksum"),
        "unexpected error: {error}"
    );
    assert_eq!(fs::read(&binary).expect("read binary"), old);
    assert!(!appended(&binary, ".prev").exists());
    assert!(!appended(&binary, ".download").exists());
}

#[tokio::test]
async fn test_rollback_without_prev_fails() {
    let dir = TestDir::new("no-prev");
    let binary = dir.path().join("bin").join("mcp-prism");
    fs::create_dir_all(binary.parent().expect("binary parent")).expect("create bin dir");
    fs::write(&binary, b"only-binary").expect("write binary");
    let options = options_for(
        "http://127.0.0.1:1/unused".to_string(),
        binary,
        "0.2.0",
        "x86_64-unknown-linux-gnu",
    );
    let error = rollback_update(&options)
        .await
        .expect_err("rollback without .prev must fail");
    assert!(
        error.to_string().contains("no previous binary"),
        "unexpected error: {error}"
    );
}

#[tokio::test]
async fn test_download_first_success_falls_back_across_injected_urls() {
    let server = MockServer::start(|_base, path| match path {
        "/bad" => MockResponse::status(503, "Service Unavailable"),
        "/good" => MockResponse::bytes(b"payload-from-third-candidate".to_vec()),
        _ => MockResponse::status(404, "Not Found"),
    })
    .await;
    let base = server.base_url();
    let options = options_for(
        format!("{base}/feed"),
        PathBuf::from("unused-binary"),
        "0.2.0",
        "x86_64-unknown-linux-gnu",
    );
    let client = build_http_client(&options).expect("build http client");

    let candidates = vec![
        format!("{base}/bad"),
        format!("{base}/missing"),
        format!("{base}/good"),
    ];
    let bytes = download_first_success(&client, &candidates)
        .await
        .expect("third candidate should succeed");
    assert_eq!(bytes, b"payload-from-third-candidate".to_vec());

    let error = download_first_success(&client, &[format!("{base}/bad"), format!("{base}/missing")])
        .await
        .expect_err("all candidates failing must error");
    assert!(
        error
            .to_string()
            .contains("all download candidates failed"),
        "unexpected error: {error}"
    );
}

#[tokio::test]
async fn test_update_manager_caches_status_apply_and_errors() {
    let target = "x86_64-unknown-linux-gnu";
    let filename = asset_name("0.2.1", target);
    let dir = TestDir::new("manager");
    let old = b"old-binary".to_vec();
    let new = b"new-binary".to_vec();
    let archive = build_tar_gz(dir.path(), "mcp-prism", &new);
    let sha256 = sha256_hex(&archive);

    let feed_filename = filename.clone();
    let feed_sha = sha256.clone();
    let archive_payload = archive.clone();
    let server = MockServer::start(move |base, path| {
        if path == "/feed" {
            let assets = release_assets_for_direct(base, &feed_filename, &feed_sha);
            let assets: Vec<(&str, String)> = assets
                .iter()
                .map(|(name, url)| (name.as_str(), url.clone()))
                .collect();
            return MockResponse::json(release_feed("v0.2.1", "notes", &assets));
        }
        if path == "/assets/SHA256SUMS" {
            return MockResponse::text(format!("{feed_sha}  {feed_filename}\n"));
        }
        if path == format!("/assets/{feed_filename}") {
            return MockResponse::bytes(archive_payload.clone());
        }
        MockResponse::status(404, "Not Found")
    })
    .await;

    let base = server.base_url();
    let binary = dir.path().join("bin").join("mcp-prism");
    fs::create_dir_all(binary.parent().expect("binary parent")).expect("create bin dir");
    fs::write(&binary, &old).expect("write old binary");
    let options = options_for(format!("{base}/feed"), binary.clone(), "0.2.0", target);

    let manager = UpdateManager::new(options.clone());
    let initial: UpdateStatus = manager.status();
    assert_eq!(initial.current_version, "0.2.0");
    assert!(initial.latest_version.is_none());
    assert!(!initial.update_available);
    assert!(initial.checked_at.is_none());
    assert!(initial.last_error.is_none());
    assert!(!initial.can_rollback);
    assert!(!initial.auto_update);

    let checked = manager.check_now().await;
    assert_eq!(checked.latest_version.as_deref(), Some("0.2.1"));
    assert!(checked.update_available);
    assert_eq!(checked.release_notes.as_deref(), Some("notes"));
    assert!(checked.checked_at.is_some());
    assert!(checked.last_error.is_none());
    // 缓存可被克隆句柄读取。
    let cloned = manager.clone();
    assert_eq!(cloned.status().latest_version.as_deref(), Some("0.2.1"));

    let applied = manager
        .apply(false)
        .await
        .expect("manager apply should succeed");
    assert!(applied.ok);
    assert_eq!(fs::read(&binary).expect("read binary"), new);
    let after_apply = manager.status();
    assert!(!after_apply.update_available);
    assert_eq!(after_apply.latest_version.as_deref(), Some("0.2.1"));
    assert!(after_apply.can_rollback);
    assert!(after_apply.last_error.is_none());

    let rolled = manager
        .rollback()
        .await
        .expect("manager rollback should succeed");
    assert!(rolled.ok);
    assert_eq!(fs::read(&binary).expect("read binary"), old);
    let after_rollback = manager.status();
    assert!(!after_rollback.can_rollback);
    assert!(after_rollback.last_error.is_none());

    // 同版本 → update_available=false。
    let mut same_options = options.clone();
    same_options.current_version = "0.2.1".to_string();
    let same_manager = UpdateManager::new(same_options);
    let same_status = same_manager.check_now().await;
    assert!(!same_status.update_available);
    assert_eq!(same_status.latest_version.as_deref(), Some("0.2.1"));

    // feed 失败 → last_error 被缓存，不清掉进程，不 panic。
    let mut bad_options = options.clone();
    bad_options.feed_url = format!("{base}/missing-feed");
    let bad_manager = UpdateManager::new(bad_options);
    let bad_status = bad_manager.check_now().await;
    assert!(bad_status.last_error.is_some());
    assert!(!bad_status.update_available);
    assert!(bad_status.checked_at.is_some());

    // 禁用后不触网、不报错；被动任务不启动。
    let mut disabled_options = options.clone();
    disabled_options.disabled = true;
    let disabled_manager = UpdateManager::new(disabled_options);
    let disabled_status = disabled_manager.check_now().await;
    assert!(disabled_status.checked_at.is_none());
    assert!(disabled_status.last_error.is_none());
    let error = disabled_manager
        .apply(false)
        .await
        .expect_err("disabled manager must refuse apply");
    assert!(
        error.to_string().contains("disabled"),
        "unexpected error: {error}"
    );
    assert!(spawn_passive_checker(disabled_manager, 3600).is_none());
    assert!(spawn_passive_checker(manager.clone(), 0).is_none());
    if let Some(handle) = spawn_passive_checker(manager, 3600) {
        handle.abort();
    }
}

#[cfg(windows)]
#[tokio::test]
async fn test_windows_zip_asset_apply_and_rollback() {
    let target = "x86_64-pc-windows-msvc";
    let filename = asset_name("0.2.1", target);
    assert!(filename.ends_with(".zip"));
    let dir = TestDir::new("windows-zip");
    let old = b"old-windows-binary".to_vec();
    let new = b"new-windows-binary".to_vec();
    let archive = build_zip(dir.path(), "mcp-prism.exe", &new);
    let sha256 = sha256_hex(&archive);

    let feed_filename = filename.clone();
    let feed_sha = sha256.clone();
    let archive_payload = archive.clone();
    let server = MockServer::start(move |base, path| {
        if path == "/feed" {
            let assets = release_assets_for_direct(base, &feed_filename, &feed_sha);
            let assets: Vec<(&str, String)> = assets
                .iter()
                .map(|(name, url)| (name.as_str(), url.clone()))
                .collect();
            return MockResponse::json(release_feed("v0.2.1", "windows notes", &assets));
        }
        if path == "/assets/SHA256SUMS" {
            return MockResponse::text(format!("{feed_sha}  {feed_filename}\n"));
        }
        if path == format!("/assets/{feed_filename}") {
            return MockResponse::bytes(archive_payload.clone());
        }
        MockResponse::status(404, "Not Found")
    })
    .await;

    let binary = dir.path().join("bin").join("mcp-prism.exe");
    fs::create_dir_all(binary.parent().expect("binary parent")).expect("create bin dir");
    fs::write(&binary, &old).expect("write old binary");
    let options = options_for(
        format!("{}/feed", server.base_url()),
        binary.clone(),
        "0.2.0",
        target,
    );

    let applied = apply_update(&options, false)
        .await
        .expect("windows zip apply should succeed");
    assert!(applied.ok);
    assert_eq!(fs::read(&binary).expect("read binary"), new);
    assert_eq!(fs::read(appended(&binary, ".prev")).expect("read prev"), old);

    let rolled = rollback_update(&options)
        .await
        .expect("windows zip rollback should succeed");
    assert!(rolled.ok);
    assert_eq!(fs::read(&binary).expect("read binary"), old);
    assert!(!appended(&binary, ".prev").exists());
}
