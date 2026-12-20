//! winit 0.30 doesn't forward Wayland file drags. Subscribe on the window's
//! own display. Winit reads the socket and the guest queue wakes the UI on demand.
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use std::{
    io::Read,
    os::{fd::AsFd, unix::net::UnixStream},
    path::PathBuf,
    time::{Duration, Instant},
};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
    backend::Backend,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_data_device::{self, WlDataDevice},
        wl_data_device_manager::{DndAction, WlDataDeviceManager},
        wl_data_offer::{self, WlDataOffer},
        wl_registry::WlRegistry,
        wl_seat::WlSeat,
    },
};

const URI_LIST: &str = "text/uri-list";

fn local_files(bytes: &[u8]) -> Vec<PathBuf> {
    String::from_utf8_lossy(bytes)
        .lines()
        .filter_map(|line| {
            let url = url::Url::parse(line).ok()?;
            if url.scheme() != "file" {
                return None;
            }
            let path = url.to_file_path().ok()?;
            path.is_file().then_some(path)
        })
        .collect()
}

struct Transfer {
    stream: UnixStream,
    bytes: Vec<u8>,
    started: Instant,
    peer: i64,
    position: egui::Pos2,
    offer: WlDataOffer,
}

#[derive(Default)]
struct State {
    surface: usize,
    peer: Option<i64>,
    offered: Option<WlDataOffer>,
    active: Option<WlDataOffer>,
    position: egui::Pos2,
    transfer: Option<Transfer>,
}

pub(super) struct Receiver {
    queue: EventQueue<State>,
    state: State,
    device: WlDataDevice,
    seat: WlSeat,
    stop: UnixStream,
    watcher: Option<std::thread::JoinHandle<()>>,
}

fn watch_events(backend: Backend, shutdown: UnixStream, wake: impl Fn()) {
    use rustix::event::{PollFd, PollFlags, poll};
    loop {
        // prepare_read closes the race with winit consuming the socket
        // between checking our queue and sleeping. Cancel the guard
        // before calling egui or waiting for winit to finish its read.
        if let Some(guard) = backend.prepare_read() {
            let mut fds = [
                PollFd::from_borrowed_fd(guard.connection_fd(), PollFlags::IN),
                PollFd::new(&shutdown, PollFlags::IN),
            ];
            match poll(&mut fds, None) {
                Err(rustix::io::Errno::INTR) => continue,
                Err(_) => break,
                Ok(_) if !fds[1].revents().is_empty() || fds[0].revents() != PollFlags::IN => break,
                Ok(_) => {}
            }
            drop(guard);
            // Winit is the reader. Avoid spinning while it drains the fd.
            std::thread::sleep(Duration::from_millis(1));
        }
        match backend.dispatch_inner_queue() {
            Ok(0) => {}
            Ok(_) => wake(),
            Err(_) => break,
        }
    }
}

impl Receiver {
    pub fn new(frame: &eframe::Frame, ctx: &egui::Context) -> Option<Self> {
        let RawDisplayHandle::Wayland(display) = frame.display_handle().ok()?.as_raw() else {
            return None;
        };
        let RawWindowHandle::Wayland(window) = frame.window_handle().ok()?.as_raw() else {
            return None;
        };
        // SAFETY: owned by the eframe app, dropped before winit's event loop.
        // Drop joins the watcher before releasing the display or its proxies.
        let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
        let conn = Connection::from_backend(backend);
        let (globals, queue) = registry_queue_init::<State>(&conn).ok()?;
        let qh = queue.handle();
        let manager: WlDataDeviceManager = globals.bind(&qh, 3..=3, ()).ok()?;
        let seat: WlSeat = globals.bind(&qh, 5..=7, ()).ok()?;
        let device = manager.get_data_device(&seat, &qh, ());
        let state = State {
            surface: window.surface.as_ptr() as usize,
            ..Default::default()
        };
        // Wayland events for this guest queue do not wake egui themselves.
        // Dispatch only already-buffered events. Winit owns socket reads.
        // This avoids submitting a GPU frame for every idle poll.
        let backend = conn.backend();
        let wake = ctx.clone();
        let (stop, shutdown) = UnixStream::pair().ok()?;
        let watcher = std::thread::Builder::new()
            .name("wayland-file-events".into())
            .spawn(move || {
                watch_events(backend, shutdown, || wake.request_repaint());
            })
            .ok()?;
        Some(Self {
            stop,
            watcher: Some(watcher),
            queue,
            state,
            device,
            seat,
        })
    }

    pub fn poll(
        &mut self,
        ctx: &egui::Context,
        peer: Option<i64>,
    ) -> (Option<egui::Pos2>, Vec<PathBuf>) {
        let s = &mut self.state;
        s.peer = peer;
        let _ = self.queue.dispatch_pending(s);
        let _ = self.queue.flush();
        let busy = s.active.is_some() || s.transfer.is_some();
        if busy {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
        let points = |p: egui::Pos2| p / ctx.zoom_factor();
        let hover = s.active.as_ref().map(|_| points(s.position));
        if let Some(mut t) = s.transfer.take() {
            let mut buf = [0; 8192];
            while t.bytes.len() <= 1024 * 1024 && t.started.elapsed() < Duration::from_secs(5) {
                match t.stream.read(&mut buf) {
                    Ok(0) => {
                        t.offer.finish();
                        t.offer.destroy();
                        if Some(t.peer) == peer {
                            return (Some(points(t.position)), local_files(&t.bytes));
                        }
                        return (hover, vec![]);
                    }
                    Ok(n) => t.bytes.extend_from_slice(&buf[..n]),
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        s.transfer = Some(t);
                        return (hover, vec![]);
                    }
                    Err(_) => break,
                }
            }
            t.offer.destroy();
        }
        (hover, vec![])
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        let _ = self.stop.shutdown(std::net::Shutdown::Both);
        if let Some(watcher) = self.watcher.take() {
            let _ = watcher.join();
        }
        if let Some(o) = self.state.active.take() {
            o.destroy()
        }
        if let Some(t) = self.state.transfer.take() {
            t.offer.destroy()
        }
        self.device.release();
        self.seat.release();
        let _ = self.queue.flush();
    }
}

wayland_client::delegate_noop!(State: ignore WlDataDeviceManager);
wayland_client::delegate_noop!(State: ignore WlSeat);
impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wayland_client::protocol::wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<WlDataOffer, ()> for State {
    fn event(
        s: &mut Self,
        offer: &WlDataOffer,
        event: wl_data_offer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_data_offer::Event::Offer { mime_type } = event
            && mime_type == URI_LIST
        {
            s.offered = Some(offer.clone());
        }
    }
}
impl Dispatch<WlDataDevice, ()> for State {
    wayland_client::event_created_child!(State,WlDataDevice,[0 => (WlDataOffer,())]);
    fn event(
        s: &mut Self,
        _: &WlDataDevice,
        event: wl_data_device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wl_data_device::Event::*;
        match event {
            Selection { id: Some(o) } => {
                o.destroy();
            }
            Enter {
                serial,
                surface,
                x,
                y,
                id: Some(o),
            } => {
                if s.offered.take().as_ref() == Some(&o)
                    && surface.id().as_ptr() as usize == s.surface
                    && s.peer.is_some()
                    && s.transfer.is_none()
                {
                    o.set_actions(DndAction::Copy, DndAction::Copy);
                    o.accept(serial, Some(URI_LIST.into()));
                    s.active = Some(o);
                    s.position = egui::pos2(x as f32, y as f32);
                } else {
                    o.accept(serial, None);
                    o.destroy();
                }
            }
            Motion { x, y, .. } => s.position = egui::pos2(x as f32, y as f32),
            Leave => {
                if let Some(o) = s.active.take() {
                    o.destroy()
                }
            }
            Drop => {
                if let Some(offer) = s.active.take() {
                    if let Some(peer) = s.peer
                        && let Ok((stream, writer)) = UnixStream::pair()
                        && stream.set_nonblocking(true).is_ok()
                    {
                        offer.receive(URI_LIST.into(), writer.as_fd());
                        s.transfer = Some(Transfer {
                            stream,
                            peer,
                            offer,
                            position: s.position,
                            bytes: vec![],
                            started: Instant::now(),
                        });
                    } else {
                        offer.destroy()
                    }
                }
            }
            _ => {}
        }
    }
}

#[test]
fn uri_list_only_accepts_local_files() {
    let path = std::env::temp_dir().join(format!("oxi drop {}", std::process::id()));
    let file = std::fs::File::create_new(&path).unwrap();
    let list = format!(
        "# comment\r\nhttps://example.org/file\r\nfile:///\r\n{}\r\n",
        url::Url::from_file_path(&path).unwrap()
    );
    let paths = local_files(list.as_bytes());
    drop(file);
    std::fs::remove_file(&path).unwrap();
    assert_eq!(paths, [path]);
}

/// Exercise the shared display with the same division of work as winit and
/// the guest queue. No application window or Telegram session is needed.
#[test]
#[ignore = "requires a running Wayland compositor"]
fn guest_queue_wakes_on_events_and_stops_while_idle() {
    let owner = Connection::connect_to_env().unwrap();
    // SAFETY: the owner outlives the watcher and all guest objects.
    let backend = unsafe { Backend::from_foreign_display(owner.backend().display_ptr()) };
    let guest = Connection::from_backend(backend.clone());
    struct Probe;
    wayland_client::delegate_noop!(Probe: ignore wayland_client::protocol::wl_callback::WlCallback);
    let queue = guest.new_event_queue::<Probe>();
    let (stop, shutdown) = UnixStream::pair().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let watcher = std::thread::spawn(move || {
        watch_events(backend, shutdown, || {
            let _ = tx.send(());
        })
    });
    assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
    let _callback = guest.display().sync(&queue.handle(), ());
    guest.flush().unwrap();
    owner.roundtrip().unwrap();
    rx.recv_timeout(Duration::from_secs(1))
        .expect("guest queue wake");
    stop.shutdown(std::net::Shutdown::Both).unwrap();
    watcher.join().unwrap();
}
