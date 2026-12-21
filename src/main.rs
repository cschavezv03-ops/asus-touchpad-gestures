mod config;
mod device;
mod gesture;
mod output;

use crate::config::{Config, DEFAULT_PATH};
use crate::gesture::Gestures;
use crate::output::{Keyboard, Output};
use std::error::Error;
use std::ffi::{OsString, c_int};
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

const HELP: &str = "Uso: asus-touchpad-gestures [OPCIONES]

  --config RUTA    Lee la configuración indicada
  --check-config   Valida la configuración y termina
  --list-devices   Enumera los touchpads compatibles con el filtro
  --dry-run        Imprime las acciones sin abrir /dev/uinput
  --help           Muestra esta ayuda
  --version        Muestra la versión";

static STOP: AtomicBool = AtomicBool::new(false);

unsafe extern "C" {
    fn signal(number: c_int, handler: extern "C" fn(c_int)) -> usize;
}

extern "C" fn stop(_: c_int) {
    STOP.store(true, Ordering::Relaxed);
}

#[derive(PartialEq, Eq)]
enum Mode {
    Run,
    Check,
    List,
    Help,
    Version,
}

struct Cli {
    config: Option<PathBuf>,
    mode: Mode,
    dry_run: bool,
}

impl Cli {
    fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Self, String> {
        let mut cli = Self {
            config: None,
            mode: Mode::Run,
            dry_run: false,
        };
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            match arg.to_str() {
                Some("--config") if cli.config.is_none() => {
                    let path = args
                        .next()
                        .filter(|path| {
                            !path.is_empty() && !path.as_encoded_bytes().starts_with(b"--")
                        })
                        .ok_or("--config requiere una ruta")?;
                    cli.config = Some(path.into());
                }
                Some("--dry-run") if !cli.dry_run => cli.dry_run = true,
                Some("--check-config") if cli.mode == Mode::Run => cli.mode = Mode::Check,
                Some("--list-devices") if cli.mode == Mode::Run => cli.mode = Mode::List,
                Some("--help") if cli.mode == Mode::Run => cli.mode = Mode::Help,
                Some("--version") if cli.mode == Mode::Run => cli.mode = Mode::Version,
                _ => return Err(format!("opción desconocida, repetida o incompatible: {arg:?}")),
            }
        }
        if cli.dry_run && cli.mode != Mode::Run {
            return Err("--dry-run se usa solo en modo de ejecución".into());
        }
        Ok(cli)
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("asus-touchpad-gestures: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let cli = Cli::parse(std::env::args_os().skip(1))?;
    match cli.mode {
        Mode::Help => {
            println!("{HELP}");
            return Ok(());
        }
        Mode::Version => {
            println!("asus-touchpad-gestures {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        _ => {}
    }

    let path = cli
        .config
        .as_deref()
        .unwrap_or_else(|| Path::new(DEFAULT_PATH));
    let config = Config::load(path, cli.config.is_none())?;
    match cli.mode {
        Mode::Check => println!("Configuración válida"),
        Mode::List => {
            for candidate in device::candidates(config.device_name.as_deref())? {
                match candidate.open() {
                    Ok(_) => println!("{}\t{}", candidate.path.display(), candidate.name),
                    Err(error) => eprintln!("{}: {error}", candidate.path.display()),
                }
            }
        }
        Mode::Run => run_daemon(config, cli.dry_run)?,
        Mode::Help | Mode::Version => unreachable!(),
    }
    Ok(())
}

fn run_daemon(config: Config, dry_run: bool) -> Result<(), Box<dyn Error>> {
    for number in [2, 15] {
        // SAFETY: SIGINT and SIGTERM accept a C handler; it only stores an atomic flag.
        if unsafe { signal(number, stop) } == usize::MAX {
            return Err(io::Error::last_os_error().into());
        }
    }

    let mut output = dry_run.then_some(Output::DryRun);
    let mut backoff = 1;
    while !STOP.load(Ordering::Relaxed) {
        let found = match device::candidates(config.device_name.as_deref()) {
            Ok(candidates) => {
                candidates
                    .into_iter()
                    .find_map(|candidate| match candidate.open() {
                        Ok(touchpad) => {
                            eprintln!("Touchpad conectado: {}", candidate.path.display());
                            Some(touchpad)
                        }
                        Err(error) => {
                            eprintln!("{}: {error}", candidate.path.display());
                            None
                        }
                    })
            }
            Err(error) => {
                eprintln!("No se pudo consultar sysfs: {error}");
                None
            }
        };
        if let Some(mut touchpad) = found {
            if output.is_none() {
                output = Some(Output::Virtual(Keyboard::create().map_err(|error| {
                    format!("no se pudo crear el teclado en /dev/uinput: {error}")
                })?));
            }
            let output = output.as_mut().unwrap();
            let (width, height) = touchpad.dimensions_mm();
            let mut gestures = Gestures::new(config.clone(), width, height);
            while !STOP.load(Ordering::Relaxed) {
                match touchpad.dispatch(&mut gestures) {
                    Ok(actions) => {
                        backoff = 1;
                        for action in actions {
                            if STOP.load(Ordering::Relaxed) {
                                break;
                            }
                            output.send(action)?;
                        }
                    }
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(error) => {
                        eprintln!("Se perdió el touchpad: {error}");
                        break;
                    }
                }
            }
        } else {
            eprintln!("No hay touchpad compatible; reintento en {backoff} s");
        }
        for _ in 0..backoff * 4 {
            if STOP.load(Ordering::Relaxed) {
                break;
            }
            thread::sleep(Duration::from_millis(250));
        }
        backoff = (backoff * 2).min(30);
    }
    Ok(())
}
