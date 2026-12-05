// Stage 0 spike: stream a headless KWin session's screen and inject input.
//
// Connects to the session's KWin, asks for a PipeWire stream of the first
// output (zkde_screencast_unstable_v1) and prints `node N`. Then reads
// commands on stdin and sends them through org_kde_kwin_fake_input:
//   move X Y      pointer to an absolute position
//   click         left button press and release
//   key CODE      evdev key code press and release (125 = Super)
//   quit
//
// SPDX-License-Identifier: GPL-3.0-or-later

use std::io::{BufRead, Write};
use std::os::fd::AsRawFd;
use std::sync::mpsc;

use wayland_client::protocol::{wl_output, wl_registry};
use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols_plasma::fake_input::client::org_kde_kwin_fake_input::OrgKdeKwinFakeInput as FakeInput;
use wayland_protocols_plasma::screencast::v1::client::zkde_screencast_stream_unstable_v1::{
    self as stream, ZkdeScreencastStreamUnstableV1 as Stream,
};
use wayland_protocols_plasma::screencast::v1::client::zkde_screencast_unstable_v1::ZkdeScreencastUnstableV1 as Screencast;

#[derive(Default)]
struct State {
    output: Option<wl_output::WlOutput>,
    screencast: Option<Screencast>,
    fake: Option<FakeInput>,
    node: Option<u32>,
    failed: Option<String>,
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(s: &mut Self, reg: &wl_registry::WlRegistry, ev: wl_registry::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        if let wl_registry::Event::Global { name, interface, version } = ev {
            match interface.as_str() {
                "wl_output" if s.output.is_none() => s.output = Some(reg.bind(name, version.min(4), qh, ())),
                "zkde_screencast_unstable_v1" => s.screencast = Some(reg.bind(name, version.min(4), qh, ())),
                "org_kde_kwin_fake_input" => s.fake = Some(reg.bind(name, version.min(5), qh, ())),
                _ => {}
            }
        }
    }
}

impl Dispatch<Stream, ()> for State {
    fn event(s: &mut Self, _: &Stream, ev: stream::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match ev {
            stream::Event::Created { node } => s.node = Some(node),
            stream::Event::Failed { error } => s.failed = Some(error),
            stream::Event::Closed => s.failed = Some("stream closed".into()),
            _ => {}
        }
    }
}

macro_rules! ignore_events {
    ($($t:ty),*) => {$(
        impl Dispatch<$t, ()> for State {
            fn event(_: &mut Self, _: &$t, _: <$t as wayland_client::Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
        }
    )*};
}
ignore_events!(wl_output::WlOutput, Screencast, FakeInput);

fn main() {
    let conn = Connection::connect_to_env().expect("no Wayland display (WAYLAND_DISPLAY)");
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();
    let mut st = State::default();
    conn.display().get_registry(&qh, ());
    queue.roundtrip(&mut st).unwrap();
    queue.roundtrip(&mut st).unwrap();
    let (Some(sc), Some(out)) = (st.screencast.clone(), st.output.clone()) else {
        eprintln!("KWin offers no screencast or no output");
        std::process::exit(1);
    };
    eprintln!("screencast: yes, fake input: {}", st.fake.is_some());
    let _stream = sc.stream_output(&out, 2 /* embedded pointer */, &qh, ());
    while st.node.is_none() && st.failed.is_none() {
        queue.blocking_dispatch(&mut st).unwrap();
    }
    if let Some(e) = st.failed {
        eprintln!("stream failed: {e}");
        std::process::exit(1);
    }
    println!("node {}", st.node.unwrap());
    std::io::stdout().flush().unwrap();

    let fake = st.fake.clone();
    if let Some(f) = &fake {
        f.authenticate("Entanglement spike".into(), "remote desktop test".into());
    }

    let (tx, rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
        let _ = tx.send("quit".into());
    });

    loop {
        queue.dispatch_pending(&mut st).unwrap();
        conn.flush().unwrap();
        while let Ok(cmd) = rx.try_recv() {
            let w: Vec<&str> = cmd.split_whitespace().collect();
            let Some(f) = &fake else { continue };
            match w.as_slice() {
                ["move", x, y] => f.pointer_motion_absolute(x.parse().unwrap(), y.parse().unwrap()),
                ["click"] => {
                    f.button(0x110, 1);
                    f.button(0x110, 0);
                }
                ["key", code] => {
                    let c: u32 = code.parse().unwrap();
                    f.keyboard_key(c, 1);
                    f.keyboard_key(c, 0);
                }
                ["quit"] => return,
                _ => eprintln!("unknown command: {cmd}"),
            }
            conn.flush().unwrap();
            println!("ok {cmd}");
            std::io::stdout().flush().unwrap();
        }
        if let Some(guard) = queue.prepare_read() {
            let mut pfd = libc::pollfd { fd: guard.connection_fd().as_raw_fd(), events: libc::POLLIN, revents: 0 };
            if unsafe { libc::poll(&mut pfd, 1, 20) } > 0 {
                let _ = guard.read();
            }
        }
    }
}
