use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use tempfile::NamedTempFile;
use tracing::{debug, info, warn};
use wait_timeout::ChildExt;

use crate::{Error, Result};

#[derive(Debug, Clone)]
pub struct CodexInvocation {
    pub argv: Vec<String>,
    pub workdir: PathBuf,
    pub input_bytes: usize,
    pub input_lines: usize,
    pub duration_ms: u128,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub raw_stdout: String,
}

/// 调用本地 `codex` CLI 进行一次生成。
///
/// 约定：
/// - 通过 `codex exec -` 从 stdin 读取 prompt；
/// - 通过 `--output-last-message` 捕获最终消息，避免解析 stdout 格式化输出；
/// - 移除子进程环境变量 `GITEA_TOKEN`，避免意外泄漏。
pub fn run_codex(
    bin: &str,
    extra_args: &[String],
    cwd: &Path,
    input: &str,
    timeout_secs: u64,
    log_label: &str,
    suppress_stdout_after_marker: Option<&str>,
) -> Result<CodexInvocation> {
    let input_bytes = input.as_bytes().len();
    let input_lines = bytecount_newlines(input.as_bytes()) + 1;

    let last_message = NamedTempFile::new()?;
    let last_message_path = last_message.path().to_path_buf();

    let mut argv = Vec::with_capacity(8 + extra_args.len());
    argv.push(bin.to_string());
    argv.push("exec".to_string());
    argv.extend(extra_args.iter().cloned());
    argv.push("--color".to_string());
    argv.push("never".to_string());
    argv.push("--output-last-message".to_string());
    argv.push(last_message_path.display().to_string());
    argv.push("-".to_string());

    let start = Instant::now();

    let mut cmd = Command::new(bin);
    cmd.current_dir(cwd);
    cmd.env_remove("GITEA_TOKEN");
    cmd.arg("exec");
    cmd.args(extra_args);
    cmd.args(["--color", "never", "--output-last-message"]);
    cmd.arg(&last_message_path);
    cmd.arg("-");
    cmd.stdin(Stdio::piped());
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());

    // 超时场景下，codex 可能会派生子进程；将其放入独立进程组，便于按组清理避免 hang 住。
    #[cfg(unix)]
    unsafe {
        use std::os::unix::process::CommandExt;
        cmd.pre_exec(|| {
            let rc = libc::setpgid(0, 0);
            if rc == 0 {
                Ok(())
            } else {
                Err(std::io::Error::last_os_error())
            }
        });
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| Error::Codex(format!("无法启动 codex：{e}")))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(input.as_bytes())?;
    } else {
        return Err(Error::Codex("无法获取 codex stdin".to_string()));
    }

    let stdout = child.stdout.take().ok_or_else(|| Error::Codex("无法获取 codex stdout".to_string()))?;
    let stderr = child.stderr.take().ok_or_else(|| Error::Codex("无法获取 codex stderr".to_string()))?;

    let stdout_handle = {
        let label = log_label.to_string();
        let marker = suppress_stdout_after_marker.map(|s| s.to_string());
        thread::spawn(move || capture_pipe(stdout, 1_000_000, PipeKind::Stdout, &label, marker.as_deref()))
    };
    let stderr_handle = {
        let label = log_label.to_string();
        thread::spawn(move || capture_pipe(stderr, 1_000_000, PipeKind::Stderr, &label, None))
    };

    let status = wait_with_heartbeat(&mut child, timeout_secs, log_label)?;

    let duration_ms = start.elapsed().as_millis();
    let raw_stdout = stdout_handle.join().unwrap_or_else(|_| Ok(String::new()))?;
    let stderr_text = stderr_handle.join().unwrap_or_else(|_| Ok(String::new()))?;

    let exit_code = status.code();

    let stdout = std::fs::read_to_string(&last_message_path).map_err(|e| {
        Error::Codex(format!(
            "读取 codex 最终输出失败（{}）：{e}",
            last_message_path.display()
        ))
    })?;

    Ok(CodexInvocation {
        argv,
        workdir: cwd.to_path_buf(),
        input_bytes,
        input_lines,
        duration_ms,
        exit_code,
        stdout,
        stderr: truncate_stderr(&stderr_text.trim_end()),
        raw_stdout: raw_stdout.trim_end().to_string(),
    })
}

fn truncate_stderr(s: &str) -> String {
    const MAX: usize = 16 * 1024;
    if s.len() <= MAX {
        return s.to_string();
    }
    let mut out = s[..MAX].to_string();
    out.push_str("\n... [TRUNCATED: stderr exceeded 16KiB]");
    out
}

#[derive(Debug, Clone, Copy)]
enum PipeKind {
    Stdout,
    Stderr,
}

fn capture_pipe(
    mut reader: impl Read,
    max_capture_bytes: usize,
    kind: PipeKind,
    log_label: &str,
    suppress_after_marker: Option<&str>,
) -> Result<String> {
    // 读完整条 pipe 以避免子进程因 pipe buffer 满而阻塞；只截断保留用于诊断的前 N 字节。
    let mut captured: Vec<u8> = Vec::with_capacity(max_capture_bytes.min(64 * 1024));
    let mut line_buf: Vec<u8> = Vec::with_capacity(8 * 1024);
    let mut stdout_suppressed = false;

    let mut chunk = [0u8; 8 * 1024];
    loop {
        let n = reader.read(&mut chunk)?;
        if n == 0 {
            break;
        }

        if captured.len() < max_capture_bytes {
            let remaining = max_capture_bytes - captured.len();
            captured.extend_from_slice(&chunk[..n.min(remaining)]);
        }

        // 日志以行为单位输出（避免把最终大段 Markdown 刷到终端）。
        line_buf.extend_from_slice(&chunk[..n]);
        let mut start = 0usize;
        for i in 0..line_buf.len() {
            if line_buf[i] != b'\n' {
                continue;
            }

            let line = &line_buf[start..i];
            start = i + 1;

            if line.is_empty() {
                continue;
            }

            let line = String::from_utf8_lossy(line);
            let line = line.trim_end_matches('\r');
            match kind {
                PipeKind::Stdout => {
                    if stdout_suppressed {
                        continue;
                    }
                    if let Some(marker) = suppress_after_marker {
                        if line.trim_start().starts_with(marker) {
                            info!(
                                "codex({}) 开始输出最终 Markdown（检测到 {:?}），后续 stdout 已省略",
                                log_label, marker
                            );
                            stdout_suppressed = true;
                            continue;
                        }
                    }
                    info!("codex({}) stdout: {}", log_label, line);
                }
                PipeKind::Stderr => {
                    // codex stderr 通常是执行轨迹/诊断信息，输出到日志便于用户感知进度。
                    info!("codex({}) stderr: {}", log_label, line);
                }
            }
        }
        if start > 0 {
            line_buf.drain(..start);
        }
    }

    if !line_buf.is_empty() {
        let line = String::from_utf8_lossy(&line_buf);
        let line = line.trim_end_matches('\r');
        match kind {
            PipeKind::Stdout => {
                if !stdout_suppressed {
                    if let Some(marker) = suppress_after_marker {
                        if line.trim_start().starts_with(marker) {
                            info!(
                                "codex({}) 开始输出最终 Markdown（检测到 {:?}），后续 stdout 已省略",
                                log_label, marker
                            );
                        } else {
                            info!("codex({}) stdout: {}", log_label, line);
                        }
                    } else {
                        info!("codex({}) stdout: {}", log_label, line);
                    }
                }
            }
            PipeKind::Stderr => info!("codex({}) stderr: {}", log_label, line),
        }
    }

    Ok(String::from_utf8_lossy(&captured).into_owned())
}

fn wait_with_heartbeat(child: &mut Child, timeout_secs: u64, log_label: &str) -> Result<std::process::ExitStatus> {
    let start = Instant::now();
    let mut next_heartbeat = Duration::from_secs(10);

    loop {
        // 用短间隔 wait_timeout 实现“心跳”日志，避免长时间无输出时用户误判卡死。
        match child.wait_timeout(Duration::from_secs(1))? {
            Some(status) => return Ok(status),
            None => {}
        }

        let elapsed = start.elapsed();
        if elapsed >= next_heartbeat {
            info!(
                "codex({}) 运行中... elapsed={}s",
                log_label,
                elapsed.as_secs()
            );
            next_heartbeat += Duration::from_secs(10);
        }

        if elapsed.as_secs() >= timeout_secs {
            warn!(
                "codex({}) 超时（>{}s），尝试终止子进程...",
                log_label, timeout_secs
            );
            kill_child_process_tree(child);
            return Err(Error::Codex(format!("codex 调用超时（>{timeout_secs}s）")));
        }
    }
}

fn kill_child_process_tree(child: &mut Child) {
    #[cfg(unix)]
    {
        let pid = child.id() as i32;
        // 先杀进程组（包含子进程），避免 stdout/stderr pipe 被后代进程持有导致 join 卡住。
        unsafe {
            let _ = libc::killpg(pid, libc::SIGKILL);
        }
    }

    let _ = child.kill();
    let _ = child.wait();
    debug!("codex 子进程已终止并回收");
}

fn bytecount_newlines(bytes: &[u8]) -> usize {
    bytes.iter().filter(|b| **b == b'\n').count()
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::{fs, os::unix::fs::PermissionsExt};
    use tempfile::TempDir;

    #[test]
    fn run_codex_reads_last_message() {
        let dir = TempDir::new().expect("tmp");
        let bin = write_fake_codex(
            dir.path(),
            r#"#!/usr/bin/env bash
set -euo pipefail
out=""
for ((i=1;i<=$#;i++)); do
  if [[ "${!i}" == "--output-last-message" ]]; then
    j=$((i+1))
    out="${!j}"
  fi
done
cat >/dev/null
cat >"$out" <<'EOF'
## Review 意见

### 1) 示例
- 严重度：low
- 分类：maintainability
- 定位：unknown
- 证据：none
- 分析：none
- 建议：none
- 置信度：low

## 待确认问题
- none

## 范围声明
- none
EOF
echo "raw-stdout"
echo "raw-stderr" 1>&2
exit 0
"#,
        );

        let inv = run_codex(
            bin.to_str().expect("bin"),
            &[],
            dir.path(),
            "input",
            5,
            "test",
            Some("## Review 意见"),
        )
        .expect("run");

        assert_eq!(inv.exit_code, Some(0));
        assert!(inv.stdout.contains("## Review 意见"));
        assert!(inv.raw_stdout.contains("raw-stdout"));
        assert!(inv.stderr.contains("raw-stderr"));
    }

    #[test]
    fn run_codex_nonzero_exit_keeps_output() {
        let dir = TempDir::new().expect("tmp");
        let bin = write_fake_codex(
            dir.path(),
            r#"#!/usr/bin/env bash
set -euo pipefail
out=""
for ((i=1;i<=$#;i++)); do
  if [[ "${!i}" == "--output-last-message" ]]; then
    j=$((i+1))
    out="${!j}"
  fi
done
cat >/dev/null
echo "hello" >"$out"
exit 42
"#,
        );

        let inv = run_codex(
            bin.to_str().expect("bin"),
            &[],
            dir.path(),
            "input",
            5,
            "test",
            None,
        )
        .expect("run");

        assert_eq!(inv.exit_code, Some(42));
        assert_eq!(inv.stdout, "hello\n");
    }

    #[test]
    fn run_codex_timeout() {
        let dir = TempDir::new().expect("tmp");
        let bin = write_fake_codex(
            dir.path(),
            r#"#!/usr/bin/env bash
set -euo pipefail
sleep 2
exit 0
"#,
        );

        let err = run_codex(
            bin.to_str().expect("bin"),
            &[],
            dir.path(),
            "input",
            1,
            "test",
            None,
        )
        .expect_err("should timeout");

        let msg = err.to_string();
        assert!(msg.contains("超时"));
    }

    fn write_fake_codex(dir: &Path, script: &str) -> PathBuf {
        let path = dir.join("fake-codex");
        fs::write(&path, script).expect("write");
        let mut perm = fs::metadata(&path).expect("meta").permissions();
        perm.set_mode(0o755);
        fs::set_permissions(&path, perm).expect("chmod");
        path
    }
}
