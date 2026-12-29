use gpui::{prelude::*, *};
use karfunkel_core::mpv::{self, Event, Mpv};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};
use windows::Win32::Foundation::HWND;
mod video_layer;
use video_layer::{BlurRegion, VideoLayer};

struct Spike {
    mpv: Arc<Mpv>,
    layer: VideoLayer,
    clicks: usize,
    start: Instant,
    size: Size<DevicePixels>,
}

impl Render for Spike {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let scale = window.scale_factor();
        let v = window.viewport_size();
        let size = size(
            DevicePixels((f32::from(v.width) * scale).round() as i32),
            DevicePixels((f32::from(v.height) * scale).round() as i32),
        );
        if size != self.size {
            self.size = size;
            self.layer.resize(size.width.0 as f32, size.height.0 as f32).unwrap();
            self.mpv.set_async("d3d11-composition-size", format!("{}x{}", size.width.0, size.height.0)).unwrap();
        }
        let t = self.start.elapsed().as_secs_f32();
        let x = 60. + 40. * (t * 1.5).sin();
        let opacity = 0.5 + 0.5 * (t * 0.7).cos().abs();
        self.layer
            .set_blurs(&[BlurRegion {
                x: x * scale,
                y: 90. * scale,
                width: 300. * scale,
                height: 180. * scale,
                radius: 12. * scale,
                opacity,
            }])
            .unwrap();
        window.request_animation_frame();
        div().size_full().relative().text_color(white()).child(
            div()
                .absolute()
                .left(px(x))
                .top(px(90.))
                .w(px(300.))
                .h(px(180.))
                .rounded(px(12.))
                .opacity(opacity)
                .bg(rgba(0x20202880))
                .border_1()
                .border_color(rgba(0xffffff30))
                .p_4()
                .flex()
                .flex_col()
                .gap_3()
                .child("GPUI over mpv")
                .child(
                    div()
                        .id("b")
                        .px_3()
                        .py_1()
                        .rounded_md()
                        .bg(rgba(0xffffff30))
                        .hover(|s| s.bg(rgba(0xffffff60)))
                        .child(format!("clicked {}", self.clicks))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.clicks += 1;
                            println!("click {}", this.clicks);
                            cx.notify();
                        })),
                ),
        )
    }
}

fn main() {
    let t0 = Instant::now();
    let files: Vec<String> = std::env::args().skip(1).collect();
    let mpv_thread = std::thread::spawn(move || {
        mpv::load(Path::new("runtime")).unwrap();
        println!("{:?} libmpv loaded", t0.elapsed());
        let mpv = Mpv::new(&[
            ("vo", "gpu-next"),
            ("gpu-api", "d3d11"),
            ("d3d11-output-mode", "composition"),
            ("d3d11-composition-size", "1280x720"),
            ("hwdec", "auto"),
            ("force-window", "immediate"),
            ("idle", "yes"),
            ("keep-open", "no"),
            ("glsl-shaders", "fsrcnnx.glsl"),
        ])
        .unwrap();
        println!("{:?} mpv ready", t0.elapsed());
        mpv.request_log("warn").unwrap();
        for p in ["display-swapchain", "vo-configured", "hwdec-current", "osd-dimensions", "path"] {
            mpv.observe(p).unwrap();
        }
        Arc::new(mpv)
    });
    gpui_platform::application().run(move |cx: &mut App| {
        println!("{:?} app running", t0.elapsed());
        let bounds = Bounds::centered(None, size(px(1000.), px(600.)), cx);
        let opening = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_background: WindowBackgroundAppearance::MicaBackdrop,
                ..Default::default()
            },
            move |window, cx| {
                println!("{:?} window", t0.elapsed());
                let RawWindowHandle::Win32(h) = HasWindowHandle::window_handle(window).unwrap().as_raw() else {
                    panic!()
                };
                let layer = VideoLayer::new(HWND(h.hwnd.get() as _)).unwrap();
                println!("{:?} layer", t0.elapsed());
                let mpv = mpv_thread.join().unwrap();
                for (i, f) in files.iter().enumerate() {
                    mpv.command_async(&["loadfile", f, if i == 0 { "replace" } else { "append" }]).unwrap();
                }
                cx.new(|_| Spike { mpv, layer, clicks: 0, start: Instant::now(), size: Size::default() })
            },
        );
        cx.spawn(async move |cx| {
            let handle = opening.await.unwrap();
            println!("{:?} open", t0.elapsed());
            let mpv = handle.update(cx, |s, _, _| s.mpv.clone()).unwrap();
            loop {
                loop {
                    match mpv.wait_event(0.) {
                        Event::None => break,
                        Event::Shutdown => return,
                        Event::Property { name, value } => {
                            println!("{:?} {name} = {value:?}", t0.elapsed());
                            if name == "display-swapchain"
                                && let Some(p) = value.as_i64()
                            {
                                handle.update(cx, |s, _, _| unsafe { s.layer.set_swap_chain(p) }.unwrap()).unwrap();
                            }
                        }
                        e => println!("{:?} {e:?}", t0.elapsed()),
                    }
                }
                cx.background_executor().timer(Duration::from_millis(5)).await;
            }
        })
        .detach();
    });
}
