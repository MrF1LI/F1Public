use super::*;
pub(crate) fn install(cli: &Invocation, ws: &Workspace) -> Result<()> {
    let application = app(cli, ws)?;
    let worker_ws = ws.clone();
    let serial = ws.device_selection(cli.device.as_deref())?;
    let (tx, rx) = mpsc::channel();
    let worker = thread::spawn(move || worker_ws.install(&application, serial.as_deref(), &tx));
    for event in rx {
        match event {
            f1tool::install::Event::Transfer(sent, total) => {
                let percent = if total > 0 {
                    sent.saturating_mul(100) / total
                } else {
                    0
                };
                output::progress(
                    cli,
                    &format!("Installing [{percent:3}%] {sent}/{total} bytes"),
                );
            }
            f1tool::install::Event::Stage(stage) => output::progress(cli, &stage),
            f1tool::install::Event::Done(_) => {}
        }
    }
    let message = worker
        .join()
        .map_err(|_| anyhow::anyhow!("Installer worker stopped"))??;
    notice(cli, &message)
}
pub(crate) fn memory(
    cli: &Invocation,
    ws: &Workspace,
    text: &str,
    encoding: Encoding,
) -> Result<()> {
    let application = app(cli, ws)?;
    let worker_ws = ws.clone();
    let serial = ws.device_selection(cli.device.as_deref())?;
    let text = text.to_owned();
    let encoding = match encoding {
        Encoding::Both => "both",
        Encoding::Utf8 => "UTF-8",
        Encoding::Utf16le => "UTF-16LE",
    };
    let (tx, rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        worker_ws.memory(&application, serial.as_deref(), &text, encoding, &tx)
    });
    let mut matches: Vec<f1tool::memory::Match> = vec![];
    let mut error = None;
    let mut output_error = None;
    for event in rx {
        if cli.json
            && !cli.copy
            && let Err(e) = output::event(&event)
        {
            ws.cancel.store(true, Ordering::Relaxed);
            output_error = Some(e);
            break;
        }
        match event {
            f1tool::memory::Event::Match { value } => {
                if let Some(previous) = matches
                    .iter_mut()
                    .find(|m| m.address == value.address && m.encoding == value.encoding)
                {
                    *previous = value;
                } else {
                    matches.push(value);
                }
            }
            f1tool::memory::Event::Error { message } => error = Some(message),
            f1tool::memory::Event::Progress {
                scanned,
                total,
                errors,
            } => output::progress(
                cli,
                &format!("Scanning {scanned}/{total} bytes · {errors} unreadable chunks"),
            ),
            f1tool::memory::Event::Attached { pid, ranges, .. } => output::progress(
                cli,
                &format!("Attached to PID {pid} · {ranges} readable mappings"),
            ),
            f1tool::memory::Event::Complete {
                limited, cancelled, ..
            } => output::progress(
                cli,
                &format!(
                    "{} matches{}{}",
                    matches.len(),
                    if limited { " (limit)" } else { "" },
                    if cancelled { " (cancelled)" } else { "" }
                ),
            ),
        }
    }
    let joined = worker
        .join()
        .map_err(|_| anyhow::anyhow!("Memory worker stopped"))?;
    if let Some(error) = output_error {
        return Err(error);
    }
    joined?;
    if !cli.json || cli.copy {
        output::value(cli, &matches)?;
    }
    if let Some(error) = error {
        bail!(error);
    }
    Ok(())
}
pub(crate) fn logcat(cli: &Invocation, ws: &Workspace, args: &LogcatArgs) -> Result<()> {
    use f1tool::logcat::{self, Event};
    ensure!(
        args.tail > 0 && args.tail <= 50_000,
        "--tail must be between 1 and 50000"
    );
    ensure!(
        args.count.is_none_or(|n| n > 0),
        "--count must be greater than zero"
    );
    ensure!(
        args.duration.is_none_or(|n| n > 0),
        "--duration must be greater than zero"
    );
    ensure!(
        !cli.copy || args.dump || args.count.is_some_and(|n| n <= 50_000),
        "Use --dump or --count (at most 50000) with --copy"
    );
    let filter = logcat::Filter::compile(&args.filter)?;
    let packages = project(cli, ws)
        .map(|p| p.apks.into_iter().map(|a| a.package).collect::<Vec<_>>())
        .unwrap_or_default();
    ensure!(
        !args.filter.contains("package:mine") || !packages.is_empty(),
        "package:mine requires a project"
    );
    let cancel = ws.cancel.clone();
    let serial = ws.device_selection(cli.device.as_deref())?;
    let dump = args.dump;
    let tail = args.tail;
    let dropped = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let drops = dropped.clone();
    let (tx, rx) = mpsc::sync_channel(2048);
    let worker = thread::spawn(move || {
        logcat::capture_device(serial.as_deref(), dump, tail, &cancel, &tx, &drops)
    });
    let started = Instant::now();
    let mut processes = std::collections::HashMap::new();
    let mut count = 0;
    let mut copied = vec![];
    let mut output_error = None;
    let mut stream_error = None;
    loop {
        if interrupted()
            || args
                .duration
                .is_some_and(|d| started.elapsed() >= Duration::from_secs(d))
        {
            ws.cancel.store(true, Ordering::Relaxed);
            break;
        }
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(Event::Processes(map)) => processes = map,
            Ok(Event::Line(line)) => {
                let Some(entry) = logcat::parse(&line) else {
                    continue;
                };
                let process = processes.get(&entry.pid).map(String::as_str).unwrap_or("");
                if logcat::rank(entry.level) < args.level as usize
                    || !filter.matches(&entry, process, &packages)
                {
                    continue;
                }
                let result = if cli.copy {
                    copied.push(json!({"entry":entry,"process":process}));
                    Ok(())
                } else if cli.json {
                    output::event(
                        &json!({"timestamp":entry.time,"pid":entry.pid,"tid":entry.tid,"level":entry.level,"tag":entry.tag,"process":process,"message":entry.message}),
                    )
                } else {
                    let line = format!(
                        "{} {:>5}-{:>5} {}/{} [{}] {}",
                        entry.time,
                        entry.pid,
                        entry.tid,
                        entry.level,
                        entry.tag,
                        process,
                        entry.message
                    );
                    if output::colors(cli) {
                        let color = match entry.level {
                            'E' | 'F' | 'A' => "31",
                            'W' => "33",
                            'I' => "32",
                            'D' => "36",
                            _ => "90",
                        };
                        output::text(cli, &format!("\x1b[{color}m{line}\x1b[0m"))
                    } else {
                        output::text(cli, &line)
                    }
                };
                if let Err(e) = result {
                    output_error = Some(e);
                    ws.cancel.store(true, Ordering::Relaxed);
                    break;
                }
                count += 1;
                if args.count.is_some_and(|n| count >= n) || (cli.copy && count >= 50_000) {
                    ws.cancel.store(true, Ordering::Relaxed);
                    break;
                }
            }
            Ok(Event::Status(status)) => output::progress(cli, &status),
            Ok(Event::End(status)) => {
                if !status.contains("snapshot complete") && !status.contains("stopped") {
                    stream_error = Some(status);
                }
                break;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    drop(rx);
    let joined = worker
        .join()
        .map_err(|_| anyhow::anyhow!("Logcat worker stopped"))?;
    if let Some(error) = output_error {
        return Err(error);
    }
    joined?;
    if let Some(error) = stream_error {
        bail!(error);
    }
    let lost = dropped.load(Ordering::Relaxed);
    if lost > 0 {
        output::progress(
            cli,
            &format!("warning: {lost} entries dropped because output could not keep up"),
        );
    }
    if cli.copy {
        output::value(cli, &copied)?;
    }
    // A duration/count limit is successful completion, not an interrupt.
    if !interrupted() {
        ws.cancel.store(false, Ordering::Relaxed);
    }
    Ok(())
}
