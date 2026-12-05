//! Sound through PulseAudio, or PipeWire's PulseAudio server.

use std::{cell::RefCell, rc::Rc, time::Duration};

use anyhow::{Context as _, Result, anyhow, bail};
use libpulse_binding::{
    callbacks::ListResult,
    context::{self, Context, FlagSet as ContextFlags},
    def::BufferAttr,
    mainloop::standard::{IterateResult, Mainloop},
    sample::{Format as PulseFormat, Spec},
    stream::Direction,
};
use libpulse_simple_binding::Simple;

use super::Format;
use crate::voice::NAMED;

/// Real-time priority for Hushroom's audio threads: above every ordinary
/// thread, and below PipeWire's own, which run at 88 or more. A
/// microphone's thread runs a step below those that play.
#[allow(dead_code)]
const REALTIME: i32 = 10;

/// Says how it raised the calling thread, or why it couldn't.
#[allow(dead_code)]
pub fn raise_priority(priority: super::Priority) -> Result<&'static str, String> {
    let (sched_priority, how) = match priority {
        super::Priority::Playback => (REALTIME, "SCHED_FIFO 10"),
        super::Priority::Capture => (REALTIME - 1, "SCHED_FIFO 9"),
    };
    let param = libc::sched_param { sched_priority };
    // SAFETY: 0 is the calling thread, and `param` outlives the call. Threads
    // it starts later begin at normal priority again.
    let raised = unsafe {
        libc::sched_setscheduler(0, libc::SCHED_FIFO | libc::SCHED_RESET_ON_FORK, &param)
    };
    if raised != 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(how)
}

pub struct Output(Simple);

impl Output {
    pub fn open(
        speaker: Option<&str>,
        name: &'static str,
        format: Format,
        queue: Option<Duration>,
    ) -> Result<Self> {
        let sink = sink(speaker)?;
        let attributes = queue
            .map(|queue| -> Result<BufferAttr> {
                Ok(BufferAttr {
                    maxlength: u32::MAX,
                    tlength: u32::try_from(format.bytes(queue))?,
                    prebuf: u32::MAX,
                    minreq: u32::MAX,
                    fragsize: u32::MAX,
                })
            })
            .transpose()?;
        open(
            Direction::Playback,
            sink.as_deref(),
            name,
            format,
            attributes.as_ref(),
        )
        .map(Self)
    }

    pub fn write(&mut self, bytes: &[u8]) -> Result<()> {
        self.0.write(bytes).map_err(|error| anyhow!("{error}"))
    }

    pub fn drain(&mut self) -> Result<()> {
        self.0.drain().map_err(|error| anyhow!("{error}"))
    }

    pub fn flush(&mut self) {
        let _ = self.0.flush();
    }

    pub fn latency(&self) -> Duration {
        self.0
            .get_latency()
            .map_or(Duration::ZERO, |latency| Duration::from_micros(latency.0))
    }
}

pub struct Input(Simple);

impl Input {
    pub fn open(
        microphone: Option<&str>,
        name: &'static str,
        format: Format,
        fragment: Duration,
    ) -> Result<Self> {
        let source = source(microphone)?;
        let attributes = BufferAttr {
            maxlength: u32::MAX,
            tlength: u32::MAX,
            prebuf: u32::MAX,
            minreq: u32::MAX,
            fragsize: u32::try_from(format.bytes(fragment))?,
        };
        open(
            Direction::Record,
            source.as_deref(),
            name,
            format,
            Some(&attributes),
        )
        .map(Self)
    }

    pub fn read(&mut self, bytes: &mut [u8]) -> Result<()> {
        self.0.read(bytes).map_err(|error| anyhow!("{error}"))
    }
}

fn open(
    direction: Direction,
    device: Option<&str>,
    name: &str,
    format: Format,
    attributes: Option<&BufferAttr>,
) -> Result<Simple> {
    let spec = Spec {
        // The samples go as they are in memory.
        format: if format.float {
            PulseFormat::FLOAT32NE
        } else {
            PulseFormat::S16NE
        },
        channels: u8::try_from(format.channels)?,
        rate: format.rate,
    };
    Simple::new(
        None, "Hushroom", direction, device, name, &spec, None, attributes,
    )
    .map_err(|error| anyhow!("{error}"))
}

/// The PulseAudio source behind a WebRTC device: its first entry is the
/// default source, prefixed "default: ", and the rest are the sources that
/// are not monitors, by description.
fn source(microphone: Option<&str>) -> Result<Option<String>> {
    device(microphone, false)
        .map_err(|error| error.context("this microphone is no longer connected"))
}

/// The PulseAudio sink behind a WebRTC playout device, named the same way.
fn sink(speakers: Option<&str>) -> Result<Option<String>> {
    device(speakers, true).map_err(|error| error.context("these speakers are no longer connected"))
}

fn device(id: Option<&str>, sink: bool) -> Result<Option<String>> {
    let Some(description) = id.and_then(|id| id.strip_prefix(NAMED)) else {
        return Ok(None);
    };
    if description.starts_with("default: ") {
        return Ok(None);
    }
    list(sink)?
        .into_iter()
        .find(|found| found.description == description)
        .map(|found| Some(found.name))
        .context("device not found")
}

/// A sink or source as the server lists it.
struct Listed {
    name: String,
    description: String,
    #[allow(dead_code)]
    index: u32,
}

/// Every sink, or every source that is not a monitor.
fn list(sinks: bool) -> Result<Vec<Listed>> {
    let mut mainloop = Mainloop::new().context("no PulseAudio main loop")?;
    let mut context = Context::new(&mainloop, "Hushroom").context("no PulseAudio context")?;
    context
        .connect(None, ContextFlags::NOFLAGS, None)
        .map_err(|error| anyhow!("{error}"))
        .context("could not reach the sound server")?;
    loop {
        iterate(&mut mainloop)?;
        match context.get_state() {
            context::State::Ready => break,
            context::State::Failed | context::State::Terminated => {
                bail!("the sound server refused Hushroom")
            }
            _ => {}
        }
    }
    let found = Rc::new(RefCell::new(Vec::new()));
    let done = Rc::new(RefCell::new(false));
    let introspect = context.introspect();
    // Each listing is its own operation type; keep whichever runs alive.
    let _sinks = sinks.then(|| {
        let found = found.clone();
        let done = done.clone();
        introspect.get_sink_info_list(move |result| match result {
            ListResult::Item(info) => {
                if let (Some(name), Some(description)) = (&info.name, &info.description) {
                    found.borrow_mut().push(Listed {
                        name: name.to_string(),
                        description: description.to_string(),
                        index: info.index,
                    });
                }
            }
            ListResult::End | ListResult::Error => *done.borrow_mut() = true,
        })
    });
    let _sources = (!sinks).then(|| {
        let found = found.clone();
        let done = done.clone();
        introspect.get_source_info_list(move |result| match result {
            ListResult::Item(info) if info.monitor_of_sink.is_none() => {
                if let (Some(name), Some(description)) = (&info.name, &info.description) {
                    found.borrow_mut().push(Listed {
                        name: name.to_string(),
                        description: description.to_string(),
                        index: info.index,
                    });
                }
            }
            ListResult::Item(_) => {}
            ListResult::End | ListResult::Error => *done.borrow_mut() = true,
        })
    });
    while !*done.borrow() {
        iterate(&mut mainloop)?;
    }
    context.disconnect();
    Ok(found.take())
}

fn iterate(mainloop: &mut Mainloop) -> Result<()> {
    match mainloop.iterate(true) {
        IterateResult::Success(_) => Ok(()),
        IterateResult::Quit(_) | IterateResult::Err(_) => {
            bail!("the sound server connection ended")
        }
    }
}

