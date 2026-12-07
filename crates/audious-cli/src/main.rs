use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result};
use audious_core::{Command, Decoder, Event, Player, PlayerConfig, output};
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "audious", version, about = "Local hi-res audio player")]
struct Cli {
	#[command(subcommand)]
	command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
	/// List output devices and the formats they support.
	Devices,
	/// Show stream details and tags for files.
	Info { files: Vec<PathBuf> },
	/// Play files in order.
	Play {
		/// Output device id or a substring of its id/name (see `audious devices`).
		#[arg(short, long)]
		device: Option<String>,
		/// Play exclusively to a sound card, bypassing PipeWire (card index, id like `USB`, or
		/// part of its name like `bifrost`). The card's PipeWire sink is suspended during
		/// playback and resumed afterwards.
		#[arg(short = 'x', long, value_name = "CARD", conflicts_with = "device")]
		exclusive: Option<String>,
		/// Volume 0.0-1.0. Anything below 1.0 disables bit-perfect output.
		#[arg(short, long, default_value_t = 1.0)]
		volume: f32,
		/// Output buffer length in milliseconds.
		#[arg(long, default_value_t = 500)]
		buffer_ms: u32,
		#[arg(required = true)]
		files: Vec<PathBuf>,
	},
}

fn main() -> Result<()> {
	env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
	match Cli::parse().command {
		Cmd::Devices => devices(),
		Cmd::Info { files } => info(&expand_paths(files)),
		Cmd::Play {
			device,
			exclusive,
			volume,
			buffer_ms,
			files,
		} => play(
			PlayerConfig {
				device,
				volume,
				buffer_ms,
				exclusive,
				..Default::default()
			},
			expand_paths(files),
		),
	}
}

fn devices() -> Result<()> {
	for d in output::list_devices()? {
		let marker = if d.is_default { " (default)" } else { "" };
		println!("{}{marker}\n  id: {}", d.name, d.id);
		if let Some(holder) = &d.busy {
			println!("  (busy: held by {holder})");
		}
		// Group identical format/rate ranges and collapse their channel counts.
		let mut groups: std::collections::BTreeMap<(String, u32, u32), Vec<u16>> =
			Default::default();
		for c in &d.configs {
			groups
				.entry((c.sample_format.to_string(), c.min_rate, c.max_rate))
				.or_default()
				.push(c.channels);
		}
		for ((fmt, min, max), mut chans) in groups {
			chans.sort_unstable();
			let ch = match (chans.first(), chans.last()) {
				(Some(a), Some(b)) if a != b => format!("{a}-{b} ch"),
				(Some(a), _) => format!("{a} ch"),
				_ => continue,
			};
			let rates = if min == max {
				format!("{min} Hz")
			} else if max == u32::MAX {
				format!("{min}+ Hz")
			} else {
				format!("{min}-{max} Hz")
			};
			println!("  - {fmt:<4} {ch:<8} {rates}");
		}
	}
	Ok(())
}

fn info(files: &[PathBuf]) -> Result<()> {
	for path in files {
		let dec = Decoder::open(path).with_context(|| format!("{}", path.display()))?;
		let i = dec.info();
		println!("{}", path.display());
		println!("  container: {}", i.container);
		println!("  codec:     {}", i.codec);
		println!("  stream:    {}", i.spec);
		if let Some(d) = i.duration {
			println!("  duration:  {}", fmt_time(d));
		}
		for (k, v) in &i.tags {
			println!("  {k}: {v}");
		}
	}
	Ok(())
}

fn play(config: PlayerConfig, files: Vec<PathBuf>) -> Result<()> {
	let player = Player::new(config)?;
	if let Some(x) = player.exclusive() {
		eprintln!("exclusive: {}", x.card);
		match &x.hardware_volume {
			Some(name) => eprintln!("volume: the sound card's {name} control (samples untouched)"),
			None => eprintln!("volume: software (below 100% is not bit-perfect)"),
		}
	}
	player.send(Command::Enqueue(files))?;

	eprintln!(
		"controls: [enter]=pause/resume  n=next  b=back  s <sec>|s +<sec>|s -<sec>=seek  v <0-1>=volume  q=quit"
	);
	let (line_tx, line_rx) = crossbeam_channel::unbounded::<String>();
	std::thread::spawn(move || {
		for line in std::io::stdin().lock().lines().map_while(Result::ok) {
			if line_tx.send(line).is_err() {
				break;
			}
		}
	});

	// Quit cleanly on Ctrl+C, so the player is dropped and the sound card is handed back to
	// PipeWire straight away after exclusive mode.
	let (stop_tx, stop_rx) = crossbeam_channel::bounded::<()>(1);
	ctrlc::set_handler(move || {
		let _ = stop_tx.try_send(());
	})
	.context("failed to install Ctrl+C handler")?;

	let mut position = Duration::ZERO;
	loop {
		crossbeam_channel::select! {
			recv(stop_rx) -> _ => {
				eprintln!();
				break;
			}
			recv(player.events()) -> evt => {
				let Ok(evt) = evt else { break };
				match evt {
					Event::TrackStarted { index, info, output, path } => {
						eprintln!("\n▶ [{}] {}", index + 1, info.display_name());
						eprintln!("  {} · {} · {}", info.codec, info.container, info.spec);
						eprintln!("  output: {output} ({path})");
						if path.exclusive {
							eprintln!("  device check: {}", path.device);
						}
					}
					Event::PathChanged(path) => eprintln!("\n  signal path: {path}"),
					Event::Position { position: p, duration, underruns } => {
						position = p;
						let total = duration.map(fmt_time).unwrap_or_else(|| "--:--".into());
						let xruns = if underruns > 0 { format!("  underruns: {underruns}") } else { String::new() };
						eprint!("\r  {} / {total}{xruns}   ", fmt_time(p));
						let _ = std::io::stderr().flush();
					}
					Event::Paused(true) => eprint!("\r  [paused]                 "),
					Event::Paused(false) => {}
					Event::Error { path, message } => match path {
						Some(p) => eprintln!("\nerror: {}: {message}", p.display()),
						None => eprintln!("\nerror: {message}"),
					},
					Event::Unreachable { message, .. } => eprintln!("\nwarning: {message}"),
					Event::VolumeChanged(v) => eprintln!("\n  volume: {:.0}% (sound card's own level)", v * 100.0),
					Event::Stopped => {}
					Event::QueueFinished => {
						eprintln!();
						break;
					}
				}
			}
			recv(line_rx) -> line => {
				let Ok(line) = line else { continue };
				let line = line.trim();
				let (cmd, arg) = line.split_once(' ').unwrap_or((line, ""));
				let arg = arg.trim();
				match cmd {
					"" | "p" => player.send(Command::TogglePause)?,
					"n" => player.send(Command::Next)?,
					"b" => player.send(Command::Previous)?,
					"q" => break,
					"s" => match parse_seek(arg, position) {
						Some(t) => player.send(Command::Seek(t))?,
						None => eprintln!("usage: s 90 | s +10 | s -10"),
					},
					"v" => match arg.parse::<f32>() {
						Ok(v) => player.send(Command::SetVolume(v))?,
						Err(_) => eprintln!("usage: v 0.5"),
					},
					_ => eprintln!("unknown command '{cmd}'"),
				}
			}
		}
	}
	Ok(())
}

/// Expand a leading `~` to the home directory. The shell doesn't do this inside quotes
/// (`"~/Music/a b.flac"`), which is an easy mistake with paths containing spaces.
fn expand_paths(files: Vec<PathBuf>) -> Vec<PathBuf> {
	let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
		return files;
	};
	files
		.into_iter()
		.map(|p| match p.strip_prefix("~") {
			Ok(rest) => home.join(rest),
			Err(_) => p,
		})
		.collect()
}

fn parse_seek(arg: &str, current: Duration) -> Option<Duration> {
	let secs = |s: &str| s.parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0);
	if let Some(rest) = arg.strip_prefix('+') {
		Some(current + Duration::from_secs_f64(secs(rest)?))
	} else if let Some(rest) = arg.strip_prefix('-') {
		Some(current.saturating_sub(Duration::from_secs_f64(secs(rest)?)))
	} else {
		Some(Duration::from_secs_f64(secs(arg)?))
	}
}

fn fmt_time(d: Duration) -> String {
	let s = d.as_secs();
	if s >= 3600 {
		format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
	} else {
		format!("{}:{:02}", s / 60, s % 60)
	}
}
