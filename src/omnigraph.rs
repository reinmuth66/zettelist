//! omnigraph CLI を呼ぶ唯一の場所。operator 設定の server target `zl` を使い、
//! `--json` の出力を読んで Transient / Permanent に分ける。

use crate::config::OmnigraphConfig;
use crate::error::Error;
use serde_json::{json, Map, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const TARGET: &str = "zl";

/// `branch merge` で返る衝突の 1 件。
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct MergeConflict {
    pub type_name: String,
    pub entity_id: String,
    pub kind: String,
}

#[derive(Clone)]
pub struct Omnigraph {
    operator_config: PathBuf,
    state_dir: PathBuf,
    /// `OMNIGRAPH_HOME`。テストで利用者の `~/.omnigraph` に触れないために使う。
    home: Option<PathBuf>,
}

impl Omnigraph {
    /// `state_dir/operator.yaml` に target `zl` を書く。
    pub fn new(cfg: &OmnigraphConfig, state_dir: &Path) -> Result<Omnigraph, Error> {
        std::fs::create_dir_all(state_dir).map_err(|e| Error::Permanent(format!("cannot create {}: {e}", state_dir.display())))?;
        let operator_config = state_dir.join("operator.yaml");
        // JSON の文字列は YAML としても正しい引用になる。
        let yaml = format!(
            "version: 1\ntargets:\n  {TARGET}:\n    kind: server\n    endpoint: {}\n    auth: {{provider: anonymous}}\n    default_graph: {}\n",
            Value::String(cfg.server.clone()),
            Value::String(cfg.graph.clone()),
        );
        // worker と CLI が同時に書いても途中の内容が見えないよう、置き換えで書く。
        let io = |e: std::io::Error| Error::Permanent(format!("cannot write {}: {e}", operator_config.display()));
        let mut tmp = tempfile::NamedTempFile::new_in(state_dir).map_err(io)?;
        tmp.write_all(yaml.as_bytes()).map_err(io)?;
        tmp.persist(&operator_config).map_err(|e| io(e.error))?;
        Ok(Omnigraph { operator_config, state_dir: state_dir.to_path_buf(), home: None })
    }

    /// 状態のディレクトリ (`operator.yaml` を書いた場所)。
    pub fn state_dir(&self) -> &Path {
        &self.state_dir
    }

    /// 書き込みの排他に使うロックファイル。`Paths::write_lock` と同じ `state_dir/write.lock`。
    pub fn write_lock(&self) -> PathBuf {
        self.state_dir.join("write.lock")
    }

    /// omnigraph に渡す `OMNIGRAPH_HOME` を指定する (テスト用)。
    pub fn with_home(mut self, home: &Path) -> Omnigraph {
        self.home = Some(home.to_path_buf());
        self
    }

    /// `omnigraph <sub> --operator-config ... --target zl <args>` を実行し、生の出力を返す。
    fn run_raw(&self, sub: &str, args: &[&str]) -> Result<Output, Error> {
        let mut cmd = Command::new("omnigraph");
        cmd.arg(sub).arg("--operator-config").arg(&self.operator_config).args(["--target", TARGET]).args(args);
        if let Some(home) = &self.home {
            cmd.env("OMNIGRAPH_HOME", home);
        }
        cmd.output().map_err(|e| Error::Transient(format!("cannot start omnigraph: {e}")))
    }

    /// `omnigraph <sub> --operator-config ... --target zl <args>` を実行し、成功時の標準出力を返す。
    fn run(&self, sub: &str, args: &[&str]) -> Result<String, Error> {
        let out = self.run_raw(sub, args)?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            Err(classify(&out))
        }
    }

    fn temp_file(&self, contents: &str) -> Result<tempfile::NamedTempFile, Error> {
        let io = |e: std::io::Error| Error::Permanent(format!("cannot write a temporary file: {e}"));
        let mut f = tempfile::NamedTempFile::new_in(&self.state_dir).map_err(io)?;
        f.write_all(contents.as_bytes()).map_err(io)?;
        f.flush().map_err(io)?;
        Ok(f)
    }

    /// JSONL の行を `--mode merge` で書き込む。
    pub fn load(&self, branch: &str, lines: &[Value]) -> Result<(), Error> {
        if lines.is_empty() {
            return Ok(());
        }
        let mut jsonl = String::new();
        for l in lines {
            jsonl.push_str(&l.to_string());
            jsonl.push('\n');
        }
        let f = self.temp_file(&jsonl)?;
        let path = f.path().to_string_lossy().into_owned();
        self.run("load", &["--data", &path, "--branch", branch, "--mode", "merge", "--json"])?;
        Ok(())
    }

    /// 読み取りクエリ。行は `rows` に入る (キーは return の式か `as` の別名、null の列は出ない)。
    pub fn query(&self, branch: &str, source: &str, params: Value) -> Result<Vec<Map<String, Value>>, Error> {
        let params = self.temp_file(&params_json(&params))?;
        let params_path = params.path().to_string_lossy().into_owned();
        let out = self.run("query", &["--branch", branch, "-e", source, "--params-file", &params_path, "--json"])?;
        rows_of(&out)
    }

    /// 書き込みのクエリ (insert / delete)。
    pub fn mutate(&self, branch: &str, source: &str, params: Value) -> Result<(), Error> {
        let params = self.temp_file(&params_json(&params))?;
        let params_path = params.path().to_string_lossy().into_owned();
        self.run("mutate", &["--branch", branch, "-e", source, "--params-file", &params_path, "--json"])?;
        Ok(())
    }

    /// `branch create ...`、`branch merge ...`、`branch delete ...` の 1 文。
    pub fn statement(&self, stmt: &str) -> Result<(), Error> {
        let mut args = vec!["-e", stmt, "--json"];
        if stmt.trim_start().starts_with("branch delete") {
            // server target では確認なしの削除を拒否されるので、明示する。
            args.push("--yes");
        }
        self.run("mutate", &args)?;
        Ok(())
    }

    /// `branch merge <from> into <into>` を実行する。
    /// 通れば `Ok(vec![])`。409 で `code` が `conflict` なら `merge_conflicts` を `Ok(conflicts)` で返す (何も変わっていない)。
    pub fn merge(&self, from: &str, into: &str) -> Result<Vec<MergeConflict>, Error> {
        let stmt = format!("branch merge {from} into {into}");
        let out = self.run_raw("mutate", &["-e", &stmt, "--json"])?;
        if out.status.success() {
            return Ok(Vec::new());
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        if let Some(conflicts) = parse_merge_conflicts(&stdout) {
            return Ok(conflicts);
        }
        Err(classify(&out))
    }

    pub fn branches(&self) -> Result<Vec<String>, Error> {
        let out = self.run("query", &["-e", "branch list", "--json"])?;
        Ok(rows_of(&out)?.into_iter().filter_map(|r| r.get("name").and_then(Value::as_str).map(String::from)).collect())
    }

    /// `branch diff <from> --into <into> --json` の `changes` を返す。
    /// ブランチがない (404 / `not_found`) ときは `Ok(None)`。
    pub fn branch_diff(&self, from: &str, into: &str) -> Result<Option<Vec<Value>>, Error> {
        let out = self.run_raw("branch", &["diff", from, "--into", into, "--json"])?;
        let stdout = String::from_utf8_lossy(&out.stdout);
        if out.status.success() {
            return Ok(Some(changes_of(&stdout)?));
        }
        if is_not_found(&stdout) {
            return Ok(None);
        }
        Err(classify(&out))
    }

    /// ブランチ全体を JSONL で書き出す (ノードとエッジが 1 行ずつ)。
    pub fn export(&self, branch: &str) -> Result<String, Error> {
        self.run("export", &["--branch", branch])
    }
}

fn params_json(params: &Value) -> String {
    if params.is_null() { json!({}).to_string() } else { params.to_string() }
}

fn rows_of(stdout: &str) -> Result<Vec<Map<String, Value>>, Error> {
    let v: Value = serde_json::from_str(stdout)
        .map_err(|e| Error::Permanent(format!("cannot read the omnigraph output: {e}: {}", truncate(stdout))))?;
    let rows = v
        .get("rows")
        .and_then(Value::as_array)
        .ok_or_else(|| Error::Permanent(format!("the omnigraph output has no rows: {}", truncate(stdout))))?;
    rows.iter()
        .map(|r| {
            r.as_object()
                .cloned()
                .ok_or_else(|| Error::Permanent(format!("a rows element is not an object: {r}")))
        })
        .collect()
}

fn changes_of(stdout: &str) -> Result<Vec<Value>, Error> {
    let v: Value = serde_json::from_str(stdout)
        .map_err(|e| Error::Permanent(format!("cannot read the omnigraph output: {e}: {}", truncate(stdout))))?;
    let changes = v
        .get("changes")
        .and_then(Value::as_array)
        .ok_or_else(|| Error::Permanent(format!("the omnigraph output has no changes: {}", truncate(stdout))))?;
    Ok(changes.clone())
}

fn is_not_found(stdout: &str) -> bool {
    let Ok(v) = serde_json::from_str::<Value>(stdout) else {
        return false;
    };
    v.get("http_status").and_then(Value::as_u64) == Some(404)
        && v.get("code").and_then(Value::as_str) == Some("not_found")
}

fn truncate(s: &str) -> String {
    s.chars().take(500).collect()
}

fn parse_merge_conflicts(stdout: &str) -> Option<Vec<MergeConflict>> {
    let v: Value = serde_json::from_str(stdout).ok()?;
    if v.get("http_status").and_then(Value::as_u64) != Some(409) {
        return None;
    }
    if v.get("code").and_then(Value::as_str) != Some("conflict") {
        return None;
    }
    let conflicts: Vec<MergeConflict> = serde_json::from_value(v.get("merge_conflicts")?.clone()).ok()?;
    if conflicts.is_empty() {
        return None;
    }
    Some(conflicts)
}

/// 失敗した omnigraph の出力を Transient / Permanent に分ける。
/// 終了コードや `code` (接続失敗でも `api_contract_mismatch` になる) では見分けず、
/// `request_dispatched` と `http_status` を見る。
fn classify(out: &Output) -> Error {
    classify_parts(&out.status.to_string(), &String::from_utf8_lossy(&out.stdout), &String::from_utf8_lossy(&out.stderr))
}

/// `classify` の本体。終了状態は文言にだけ使うので、文字列で受ける (テストで合成した出力を渡せる)。
///
/// HTTP の応答がある (`http_status`) ときは状態コードで決める: 5xx、429 (書き込み前の拒否で
/// `Retry-After` 後に再試行できる)、408 は Transient、そのほかの 4xx は Permanent。
/// 応答がないときは、`request_dispatched` が false (送っていない) でも、false でない
/// (送ったあとに切れた、サーバーの再起動、CLI の時間切れ) でも Transient にする。
/// 待ち行列の仕事はどれも冪等なので、送ったあとに切れても再実行して構わない。
fn classify_parts(status: &str, stdout: &str, stderr: &str) -> Error {
    if let Ok(v) = serde_json::from_str::<Value>(stdout) {
        let message = v.get("error").and_then(Value::as_str).unwrap_or(stdout).to_string();
        let transient = match v.get("http_status").and_then(Value::as_u64) {
            Some(s) => s >= 500 || s == 429 || s == 408,
            None => true,
        };
        return if transient { Error::Transient(message) } else { Error::Permanent(message) };
    }
    // `--json` のない呼び出し (export) は、標準エラーの文で見分ける。
    let text = stderr.trim().to_string();
    let message = if text.is_empty() { format!("omnigraph failed ({status})") } else { text };
    let transient = message.contains("this data request was not sent")
        || message.contains("connection failed")
        || (500..600).any(|s| message.contains(&format!("HTTP {s}")));
    if transient { Error::Transient(message) } else { Error::Permanent(message) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(e: &Error) -> &'static str {
        match e {
            Error::Transient(_) => "Transient",
            Error::Permanent(_) => "Permanent",
            Error::Invalid(_) => "Invalid",
        }
    }

    fn json_out(v: Value) -> Error {
        classify_parts("exit status: 1", &v.to_string(), "")
    }

    #[test]
    fn http_5xx_is_transient() {
        let e = json_out(json!({"error":"boom","http_status":503,"request_dispatched":true}));
        assert_eq!(kind(&e), "Transient");
    }

    #[test]
    fn http_4xx_is_permanent_even_with_api_contract_mismatch() {
        let e = json_out(json!({"error":"bad","code":"api_contract_mismatch","http_status":400,"request_dispatched":true}));
        assert_eq!(kind(&e), "Permanent");
        let e = json_out(json!({"error":"nope","http_status":404,"request_dispatched":true}));
        assert_eq!(kind(&e), "Permanent");
    }

    #[test]
    fn http_429_and_408_are_transient() {
        assert_eq!(kind(&json_out(json!({"error":"slow down","http_status":429,"request_dispatched":true}))), "Transient");
        assert_eq!(kind(&json_out(json!({"error":"timeout","http_status":408,"request_dispatched":true}))), "Transient");
    }

    #[test]
    fn no_status_is_transient_whether_or_not_dispatched() {
        let not_sent = json_out(json!({"error":"connection failed","code":"api_contract_mismatch","request_dispatched":false}));
        assert_eq!(kind(&not_sent), "Transient");
        let sent = json_out(json!({"error":"connection closed","code":"api_contract_mismatch","request_dispatched":true}));
        assert_eq!(kind(&sent), "Transient");
        let unknown = json_out(json!({"error":"timed out"}));
        assert_eq!(kind(&unknown), "Transient");
    }

    #[test]
    fn non_json_stderr_is_classified_by_text() {
        let e = classify_parts("exit status: 1", "", "error: connection failed: refused");
        assert_eq!(kind(&e), "Transient");
        let e = classify_parts("exit status: 1", "", "error: HTTP 502 bad gateway");
        assert_eq!(kind(&e), "Transient");
        let e = classify_parts("exit status: 1", "", "error: unknown flag");
        assert_eq!(kind(&e), "Permanent");
        let e = classify_parts("exit status: 2", "", "");
        assert_eq!(kind(&e), "Permanent");
    }

    #[test]
    fn parse_merge_conflicts_extracts_409_conflict_entries() {
        let raw = r#"{"error":"merge conflicts: node type 'Source', entity id 'isbn:4' (divergent_update)","code":"conflict","disposition":{"effects":"none","action":"refresh"},"merge_conflicts":[{"entity_kind":"node","type_name":"Source","entity_id":"isbn:4","kind":"divergent_update","message":"divergent update for id 'isbn:4'"}],"http_status":409}"#;
        assert_eq!(
            parse_merge_conflicts(raw),
            Some(vec![MergeConflict {
                type_name: "Source".into(),
                entity_id: "isbn:4".into(),
                kind: "divergent_update".into(),
            }])
        );
        // 409 以外、code が conflict 以外、空の配列は None
        assert_eq!(parse_merge_conflicts(&json!({"http_status":500,"code":"conflict","merge_conflicts":[{"type_name":"Source","entity_id":"a","kind":"divergent_update"}]}).to_string()), None);
        assert_eq!(parse_merge_conflicts(&json!({"http_status":409,"code":"other","merge_conflicts":[{"type_name":"Source","entity_id":"a","kind":"divergent_update"}]}).to_string()), None);
        assert_eq!(parse_merge_conflicts(&json!({"http_status":409,"code":"conflict","merge_conflicts":[]}).to_string()), None);
    }

    #[test]
    fn branch_diff_helpers_parse_changes_and_404_not_found() {
        let raw = r#"{"changes":[{"kind":"edge","op":"insert"}]}"#;
        assert_eq!(changes_of(raw).unwrap().len(), 1);
        assert!(changes_of(r#"{"changes":[]}"#).unwrap().is_empty());
        assert!(changes_of(r#"{"rows":[]}"#).is_err());

        assert!(is_not_found(
            r#"{"error":"branch 'review' not found","code":"not_found","http_status":404}"#
        ));
        assert!(!is_not_found(
            r#"{"error":"bad","code":"other","http_status":404}"#
        ));
        assert!(!is_not_found(
            r#"{"error":"down","code":"not_found","http_status":500}"#
        ));
    }
}
