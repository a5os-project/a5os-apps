mod model;
mod render;

use crossterm::{
    cursor::{Hide, MoveTo, Show},
    event::{self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyEventKind},
    execute, queue,
    style::{Print, ResetColor},
    terminal::{self, Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen},
};
use model::{App, Sample, View, Worker};
use render::{History, Screen};
use signal_hook::{
    consts::{SIGHUP, SIGINT, SIGQUIT, SIGTERM},
    iterator::Signals,
};
use std::{
    env,
    io::{self, IsTerminal, Write},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const HELP: &str = "A5OS System Monitor · a5top
Usage: a5top [--once] [-f NAME|PID] [-u MS] [--gpu] [--no-color]

  -1, --once       Print one snapshot (automatic outside a terminal)
  -f, --filter     Match a process name or exact PID
  -u, --update     Refresh every 250–60000 ms (default 1000)
  -g, --gpu        Include GPU sensors when available
  -b, --no-color   Disable colors (also respects NO_COLOR)
  -v, --version    Show version
  -h, --help       Show help

  ↑↓ or j/k move   Home follow top   Page Up/Down scroll
  / find   Ctrl+U clear input   Enter inspect threads   Esc back
  c CPU   m memory   i PID   p pause   g GPU   e request quit   q exit";

const WARMUP: Duration = Duration::from_millis(150);

fn run() -> io::Result<()> {
    let mut args = env::args().skip(1);
    let mut app = App::default();
    let mut once = !io::stdout().is_terminal()
        || !io::stdin().is_terminal()
        || env::var("TERM").as_deref() == Ok("dumb");
    let mut interval = Duration::from_secs(1);
    let mut color = env::var_os("NO_COLOR").is_none();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => return writeln!(io::stdout(), "{HELP}"),
            "-v" | "--version" => {
                return writeln!(io::stdout(), "a5top {}", env!("CARGO_PKG_VERSION"));
            }
            "-1" | "--once" => once = true,
            "-g" | "--gpu" => app.view.gpu = true,
            "-b" | "--no-color" => color = false,
            "-f" | "--filter" => {
                app.filter = args
                    .next()
                    .ok_or_else(|| io::Error::other("expected name or PID"))?
            }
            "-u" | "--update" => {
                let ms = args
                    .next()
                    .and_then(|v| v.parse().ok())
                    .filter(|v| (250..=60000).contains(v))
                    .ok_or_else(|| io::Error::other("expected 250–60000 milliseconds"))?;
                interval = Duration::from_millis(ms);
            }
            _ => return Err(io::Error::other("unknown option · see a5top --help")),
        }
    }
    app.update_scope();
    if once {
        let mut worker = Worker::default();
        let start = Instant::now();
        worker.sample(&app.view)?;
        thread::sleep(WARMUP.saturating_sub(start.elapsed()));
        app.accept(worker.sample(&app.view)?);
        let screen = Screen {
            width: 100,
            height: 28,
            color: false,
            once: true,
        };
        let (lines, _) = screen.lines(&app, &History::default());
        return writeln!(io::stdout(), "{}", lines.join("\n"));
    }
    interactive(app, interval, color)
}

fn main() -> std::process::ExitCode {
    if let Err(e) = run()
        && e.kind() != io::ErrorKind::BrokenPipe
    {
        eprintln!("a5top: {e}");
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}

struct Terminal;
impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = execute!(
            io::stdout(),
            ResetColor,
            DisableBracketedPaste,
            Show,
            LeaveAlternateScreen
        );
        let _ = terminal::disable_raw_mode();
    }
}

enum Message {
    Input(io::Result<Event>),
    Ready(View, io::Result<Box<Sample>>),
    Quit,
}

fn interactive(mut app: App, interval: Duration, color: bool) -> io::Result<()> {
    let mut signals = Signals::new([SIGINT, SIGTERM, SIGHUP, SIGQUIT])?;
    let (send, events) = mpsc::sync_channel(16);
    let quit = send.clone();
    thread::spawn(move || {
        if signals.forever().next().is_some() {
            let _ = quit.send(Message::Quit);
        }
    });
    let (width, height) = terminal::size()?;
    let mut screen = Screen {
        width: width.into(),
        height: height.into(),
        color,
        once: false,
    };
    terminal::enable_raw_mode()?;
    let _guard = Terminal;
    execute!(
        io::stdout(),
        EnterAlternateScreen,
        Hide,
        EnableBracketedPaste,
        Clear(ClearType::All)
    )?;
    let input = send.clone();
    thread::spawn(move || {
        loop {
            let e = event::read();
            let failed = e.is_err();
            if input.send(Message::Input(e)).is_err() || failed {
                break;
            }
        }
    });
    // One scan in flight, no backlog. Input and resize never wait for procfs
    // or driver initialization. Pausing leaves all threads blocked on events.
    let (request, work) = mpsc::sync_channel::<View>(1);
    thread::spawn(move || {
        let mut worker = Worker::default();
        for view in work {
            let result = worker.sample(&view).map(Box::new);
            if send.send(Message::Ready(view, result)).is_err() {
                break;
            }
        }
    });
    let mut next = Instant::now();
    let mut warming = true;
    let mut busy = false;
    let mut need_scope = false;
    let mut history = History::default();
    let mut previous = Vec::new();
    let mut buffer = Vec::new();
    let mut page = 1;
    loop {
        if !busy && (!app.paused || need_scope) && Instant::now() >= next {
            request
                .send(app.view.clone())
                .map_err(|_| io::Error::other("sampler stopped"))?;
            busy = true;
            next = Instant::now() + if warming { WARMUP } else { interval };
            warming = false;
        }
        let message = if busy || app.paused {
            events
                .recv()
                .map_err(|_| io::Error::other("event channel closed"))?
        } else {
            match events.recv_timeout(next.saturating_duration_since(Instant::now())) {
                Ok(m) => m,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(_) => return Err(io::Error::other("event channel closed")),
            }
        };
        let before = app.view.clone();
        let paused = app.paused;
        match message {
            Message::Quit => break,
            Message::Input(event) => match event? {
                Event::Resize(w, h) => {
                    app.confirm = None;
                    screen.width = w.into();
                    screen.height = h.into();
                    previous.clear();
                    queue!(buffer, Clear(ClearType::All))?;
                }
                Event::Key(key) if key.kind != KeyEventKind::Release => {
                    if screen.too_small() {
                        if matches!(key.code, event::KeyCode::Char('q'))
                            || (key.code == event::KeyCode::Char('c')
                                && key.modifiers.contains(event::KeyModifiers::CONTROL))
                        {
                            break;
                        }
                        continue;
                    }
                    if app.key(key, page) {
                        break;
                    }
                }
                Event::Paste(text) => app.paste(&text),
                _ => continue,
            },
            Message::Ready(view, result) => {
                busy = false;
                if view != app.view || (app.paused && !need_scope) {
                    continue;
                }
                need_scope = false;
                match result {
                    Ok(sample) => {
                        history.record(&sample.readings);
                        app.accept(*sample);
                    }
                    Err(_) if view.parent.is_some() => {
                        app.back();
                        app.message = "Process exited or threads unavailable".into();
                    }
                    Err(e) => return Err(e),
                }
            }
        }
        need_scope |= before.pid != app.view.pid;
        if before != app.view || (paused && !app.paused) {
            warming = true;
            next = Instant::now();
        }
        let (lines, visible) = screen.lines(&app, &history);
        page = visible;
        for (i, line) in lines.iter().enumerate() {
            if previous.get(i) != Some(line) {
                queue!(
                    buffer,
                    MoveTo(0, i as u16),
                    Clear(ClearType::CurrentLine),
                    Print(line)
                )?;
            }
        }
        if !buffer.is_empty() {
            let mut out = io::stdout().lock();
            out.write_all(&buffer)?;
            out.flush()?;
            buffer.clear();
        }
        previous = lines;
    }
    Ok(())
}
