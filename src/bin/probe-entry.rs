use std::env;
use std::error::Error;
use std::fs;
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

// The default probe resolves the original resource without executing it.
const PROBE: &str = include_str!("entry.tjs");

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn windows_argument(name: &str, path: &Path) -> Result<String> {
    let value = path.to_str().ok_or("path is not valid Unicode")?;
    Ok(format!("-{name}={value}"))
}

fn read_report(path: &Path) -> Result<String> {
    let bytes = fs::read(path)?;
    if let Some(body) = bytes.strip_prefix(&[0xff, 0xfe]) {
        let (pairs, remainder) = body.as_chunks::<2>();
        if !remainder.is_empty() {
            return Err("truncated UTF-16 probe report".into());
        }
        let words: Vec<_> = pairs.iter().copied().map(u16::from_le_bytes).collect();
        return Ok(String::from_utf16(&words)?);
    }
    Ok(String::from_utf8(bytes)?
        .trim_start_matches('\u{feff}')
        .to_owned())
}

fn run() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let expected = match args.get(2).and_then(|arg| arg.to_str()) {
        None if args.len() == 2 => "entry-verified",
        Some("--initialize") if args.len() == 3 => "original-inspected",
        Some("--common-line") if args.len() == 3 => "common-line-verified",
        _ => {
            return Err(
            "usage: probe-entry <path-to-dracuriot-exe> <results-directory> [--initialize | --common-line]".into(),
        );
        }
    };
    let executable = std::path::absolute(&args[0])?;
    let game = executable.parent().ok_or("missing game directory")?;
    if !executable.is_file() || !game.join("data.xp3").is_file() {
        return Err("expected the game executable alongside data.xp3".into());
    }
    let root = std::path::absolute(&args[1])?;
    fs::create_dir_all(&root)?;
    let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
    let run = root.join(format!("entry-{timestamp}-{}", std::process::id()));
    fs::create_dir(&run)?;
    let data = run.join("data");
    fs::create_dir(&data)?;
    let script = run.join("galclipper-probe.tjs");
    fs::write(&script, PROBE)?;
    if expected != "entry-verified" {
        fs::write(data.join("initialize"), b"")?;
    }
    if expected == "common-line-verified" {
        let scene = include_str!("common-entry.ks")
            .lines()
            .collect::<Vec<_>>()
            .join("\r\n");
        let encoded: Vec<u8> = std::iter::once(0xfeff)
            .chain(scene.encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect();
        fs::write(data.join("common-entry.ks"), encoded)?;
    }
    let active = data.join("active");
    fs::write(&active, b"active")?;
    println!("run: {}", run.display());
    let mut child = Command::new(&executable)
        .current_dir(game)
        .env("SteamAppId", "1340140")
        .arg(windows_argument("datapath", &data)?)
        .arg(windows_argument("startup", &script)?)
        .stdin(Stdio::null())
        .stdout(fs::File::create(run.join("stdout.log"))?)
        .stderr(fs::File::create(run.join("stderr.log"))?)
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(120);
    let marker = data.join("entry.txt");
    // Steam can replace the launcher. The marker in this fresh directory
    // identifies the actual game instance across the handoff.
    let outcome = loop {
        if let Ok(report) = read_report(&marker)
            && let Some(last) = report.lines().last()
            && (last == expected || last.starts_with("error="))
        {
            break last.to_owned();
        }
        if let Some(status) = child.try_wait()?
            && !status.success()
            && status.code() != Some(53)
        {
            break format!("game terminated: {status}");
        }
        if Instant::now() >= deadline {
            if child.try_wait()?.is_none() {
                child.kill()?;
                child.wait()?;
            }
            break "timeout".to_string();
        }
        thread::sleep(Duration::from_millis(100));
    };
    fs::remove_file(active)?;
    let report = match read_report(&marker) {
        Ok(report) => report,
        Err(e) => {
            fs::write(
                run.join("result.txt"),
                format!("{outcome}\nmarker error: {e}\n"),
            )?;
            return Err(format!("{outcome}; could not verify startup marker: {e}").into());
        }
    };
    fs::write(run.join("result.txt"), format!("{outcome}\n{report}\n"))?;
    if outcome != expected {
        return Err(format!("{outcome}\n{report}").into());
    }
    println!("{outcome}\n{report}");
    Ok(())
}
