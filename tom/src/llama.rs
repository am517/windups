//! Call llama.cpp as configured: the `llama-embedding` binary, or an already-running
//! `llama-server --embedding`. Nothing here downloads a model.
use crate::Embedder;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Embed via `llama-embedding -m <gguf> -p <text> --embd-output-format json`.
pub struct LlamaBinary {
    pub binary: PathBuf,
    pub model_file: PathBuf,
    pub model_name: String,
}

impl Embedder for LlamaBinary {
    fn model(&self) -> &str {
        &self.model_name
    }
    fn embed(&self, text: &str) -> Option<Vec<f32>> {
        let out = Command::new(&self.binary)
            .arg("-m")
            .arg(&self.model_file)
            .arg("-p")
            .arg(text)
            .arg("--embd-output-format")
            .arg("json")
            .arg("--embd-normalize")
            .arg("2")
            .output()
            .ok()?;
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        if !out.status.success() {
            return None;
        }
        parse_embedding(&stdout).or_else(|| parse_embedding(&stderr))
    }
}

/// Embed via HTTP against an already-running llama-server (`/v1/embeddings`, then `/embedding`).
pub struct LlamaServer {
    pub base: String,
    pub model_name: String,
}

impl Embedder for LlamaServer {
    fn model(&self) -> &str {
        &self.model_name
    }
    fn embed(&self, text: &str) -> Option<Vec<f32>> {
        let base = self.base.trim_end_matches('/');
        let openai = format!("{base}/v1/embeddings");
        let body = serde_json::json!({ "input": text, "model": self.model_name });
        if let Some(v) = post_json(&openai, &body).and_then(|v| parse_embedding_value(&v)) {
            return Some(v);
        }
        let legacy = format!("{base}/embedding");
        let body = serde_json::json!({ "content": text });
        post_json(&legacy, &body).and_then(|v| parse_embedding_value(&v))
    }
}

fn post_json(url: &str, body: &Value) -> Option<Value> {
    let resp = ureq::Agent::new_with_defaults()
        .post(url)
        .header("Content-Type", "application/json")
        .send_json(body.clone())
        .ok()?;
    resp.into_body().read_json().ok()
}

/// Pull a float vector out of llama.cpp JSON: a bare array, `{"embedding":[...]}`,
/// or OpenAI-style `{"data":[{"embedding":[...]}]}`.
pub fn parse_embedding(text: &str) -> Option<Vec<f32>> {
    let text = text.trim();
    if let Ok(v) = serde_json::from_str::<Value>(text)
        && let Some(e) = parse_embedding_value(&v)
    {
        return Some(e);
    }
    // Skip log lines and take the last JSON value on stdout.
    for line in text.lines().rev() {
        let line = line.trim();
        if let Ok(v) = serde_json::from_str::<Value>(line)
            && let Some(e) = parse_embedding_value(&v)
        {
            return Some(e);
        }
    }
    None
}

fn parse_embedding_value(v: &Value) -> Option<Vec<f32>> {
    let as_f32 = |arr: &Vec<Value>| -> Option<Vec<f32>> {
        arr.iter()
            .map(|x| x.as_f64().map(|f| f as f32))
            .collect::<Option<Vec<_>>>()
            .filter(|v| !v.is_empty())
    };
    if let Some(arr) = v.as_array() {
        return as_f32(arr);
    }
    if let Some(arr) = v.get("embedding").and_then(Value::as_array) {
        return as_f32(arr);
    }
    if let Some(arr) = v
        .get("data")
        .and_then(Value::as_array)
        .and_then(|d| d.first())
        .and_then(|d| d.get("embedding"))
        .and_then(Value::as_array)
    {
        return as_f32(arr);
    }
    None
}

pub fn binary_on_path(name: &str) -> bool {
    let p = Path::new(name);
    if p.is_absolute() || name.contains('/') {
        return p.is_file();
    }
    std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).any(|dir| dir.join(name).is_file()))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedding_json_shapes_are_parsed() {
        assert_eq!(parse_embedding("[1, 2, 3.5]").unwrap(), vec![1.0, 2.0, 3.5]);
        assert_eq!(
            parse_embedding(r#"{"embedding":[0.25,-0.5]}"#).unwrap(),
            vec![0.25, -0.5]
        );
        assert_eq!(
            parse_embedding(r#"{"data":[{"embedding":[1,0]}]}"#).unwrap(),
            vec![1.0, 0.0]
        );
        let noisy = "llama_model_loader: loaded\n[0, 1, 0]\n";
        assert_eq!(parse_embedding(noisy).unwrap(), vec![0.0, 1.0, 0.0]);
        assert!(parse_embedding("not json").is_none());
    }

    #[test]
    fn a_stand_in_binary_returns_a_vector() {
        let d = tempfile::tempdir().unwrap();
        let bin = d.path().join("llama-embedding");
        std::fs::write(
            &bin,
            "#!/bin/sh\nwhile [ $# -gt 0 ]; do\n  if [ \"$1\" = \"-p\" ]; then t=\"$2\"; shift 2; continue; fi\n  shift\ndone\ncase \"$t\" in\n  *river*) echo '[1,0,0,0]' ;;\n  *loaf*) echo '[0,1,0,0]' ;;\n  *) echo '[0,0,1,0]' ;;\nesac\n",
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut p = std::fs::metadata(&bin).unwrap().permissions();
            p.set_mode(0o755);
            std::fs::set_permissions(&bin, p).unwrap();
        }
        let e = LlamaBinary {
            binary: bin,
            model_file: d.path().join("unused.gguf"),
            model_name: "stand-in".into(),
        };
        assert_eq!(
            e.embed("the river froze").unwrap(),
            vec![1.0, 0.0, 0.0, 0.0]
        );
        assert_eq!(
            e.embed("a loaf of bread").unwrap(),
            vec![0.0, 1.0, 0.0, 0.0]
        );
    }
}
