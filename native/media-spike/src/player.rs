//! Decode worker.
//!
//! One outstanding request at a time keeps memory bounded and makes the UI own
//! the presentation clock (same separation `SequenceVideo` uses: the decoder is
//! not the clock). Commands and decoded frames carry a serial so stale work
//! after a seek / clip switch is ignored by the caller.

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::decode::{VideoDecoder, VideoInfo};

pub enum Command {
    Request { serial: u64 },
    Seek { ms: u64, serial: u64 },
    Next,
    Prev,
    Load { index: usize },
    Quit,
}

pub enum Event {
    Opened {
        index: usize,
        path: PathBuf,
        info: VideoInfo,
    },
    Frame {
        serial: u64,
        frame: crate::decode::Frame,
    },
    Eof {
        index: usize,
    },
    Seeked {
        serial: u64,
    },
    Error {
        message: String,
        path: Option<PathBuf>,
    },
}

pub struct Player {
    commands: Sender<Command>,
    events: Receiver<Event>,
    thread: Option<JoinHandle<()>>,
    pub paths: Vec<PathBuf>,
}

impl Player {
    pub fn new(
        paths: Vec<PathBuf>,
        options: crate::decode::DecoderOptions,
    ) -> anyhow::Result<Self> {
        if paths.is_empty() {
            anyhow::bail!("no media files given");
        }
        let (command_tx, command_rx) = channel();
        let (event_tx, event_rx) = channel();
        let worker_paths = paths.clone();
        let thread = std::thread::Builder::new()
            .name("media-decode".into())
            .spawn(move || worker(worker_paths, options, command_rx, event_tx))
            .map_err(|error| anyhow::anyhow!("spawn decode thread: {error}"))?;
        Ok(Self {
            commands: command_tx,
            events: event_rx,
            thread: Some(thread),
            paths,
        })
    }

    pub fn request(&self, serial: u64) {
        let _ = self.commands.send(Command::Request { serial });
    }

    pub fn seek(&self, ms: u64, serial: u64) {
        let _ = self.commands.send(Command::Seek { ms, serial });
    }

    pub fn next(&self) {
        let _ = self.commands.send(Command::Next);
    }

    pub fn prev(&self) {
        let _ = self.commands.send(Command::Prev);
    }

    pub fn load(&self, index: usize) {
        let _ = self.commands.send(Command::Load { index });
    }

    pub fn try_recv(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }

    pub fn set_paths(&self, _paths: Vec<PathBuf>) {
        // Playlist mutation is intentionally not part of this spike's metrics;
        // CLI args and drag/drop reload the process in the README recipes.
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Quit);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn worker(
    paths: Vec<PathBuf>,
    options: crate::decode::DecoderOptions,
    commands: Receiver<Command>,
    events: Sender<Event>,
) {
    let mut index = 0usize;
    let mut decoder: Option<Box<dyn VideoDecoder>> = None;
    let open = |index: usize,
                decoder: &mut Option<Box<dyn VideoDecoder>>,
                events: &Sender<Event>,
                options: &crate::decode::DecoderOptions| {
        let path = paths[index].clone();
        match crate::decode::open(&path, options) {
            Ok(next) => {
                let info = next.info().clone();
                *decoder = Some(next);
                let _ = events.send(Event::Opened { index, path, info });
                true
            }
            Err(error) => {
                let _ = events.send(Event::Error {
                    message: error.to_string(),
                    path: Some(path),
                });
                false
            }
        }
    };
    while let Ok(command) = commands.recv() {
        match command {
            Command::Quit => break,
            Command::Request { serial } => {
                if decoder.is_none() && !open(index, &mut decoder, &events, &options) {
                    continue;
                }
                let Some(active) = decoder.as_mut() else {
                    continue;
                };
                match active.next_frame() {
                    Ok(Some(frame)) => {
                        let _ = events.send(Event::Frame { serial, frame });
                    }
                    Ok(None) => {
                        let _ = events.send(Event::Eof { index });
                    }
                    Err(error) => {
                        let path = paths.get(index).cloned();
                        let _ = events.send(Event::Error {
                            message: error.to_string(),
                            path,
                        });
                        decoder = None;
                    }
                }
            }
            Command::Seek { ms, serial } => {
                if decoder.is_none() && !open(index, &mut decoder, &events, &options) {
                    continue;
                }
                if let Some(active) = decoder.as_mut() {
                    match active.seek(Duration::from_millis(ms)) {
                        Ok(()) => {
                            let _ = events.send(Event::Seeked { serial });
                        }
                        Err(error) => {
                            let _ = events.send(Event::Error {
                                message: error.to_string(),
                                path: paths.get(index).cloned(),
                            });
                            decoder = None;
                        }
                    }
                }
            }
            Command::Next => {
                index = (index + 1).min(paths.len().saturating_sub(1));
                decoder = None;
                open(index, &mut decoder, &events, &options);
            }
            Command::Prev => {
                index = index.saturating_sub(1);
                decoder = None;
                open(index, &mut decoder, &events, &options);
            }
            Command::Load { index: wanted } => {
                if wanted < paths.len() {
                    index = wanted;
                    decoder = None;
                    open(index, &mut decoder, &events, &options);
                }
            }
        }
    }
}
