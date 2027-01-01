use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop};
use tao::window::WindowBuilder;

// TikTok's own page in WebView2: the password and session never pass through the app
pub fn run() -> ! {
    let events = EventLoop::new();
    let window = WindowBuilder::new().with_title("TikTok LIVE Producer").build(&events).expect("window");
    let _view = wry::WebViewBuilder::new()
        .with_url("https://livecenter.tiktok.com/producer")
        .build(&window)
        .expect("WebView2 runtime is required");
    events.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        if let Event::WindowEvent { event: WindowEvent::CloseRequested, .. } = event {
            *flow = ControlFlow::Exit;
        }
    })
}
