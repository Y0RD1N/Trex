//! La esfera: la presencia de trex en la pantalla mientras se conversa. De `src/orb/main.ts`.
//!
//! Es una ventana aparte, transparente y siempre encima, que no toma el foco y deja pasar los clics (ver `place.rs`). El motor de la voz
//! la maneja desde sus hilos con [`Pane`]; aquí esas órdenes van por un canal a una tarea de la interfaz. La pinta el procesador de fondo
//! y solo mientras se ve: escondida no hay nada en marcha, y a los dos minutos el motor la destruye.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc as wait, Arc};
use std::time::{Duration, Instant};

use gpui_kit::*;
use image::RgbaImage;
use tokio::sync::mpsc;
use trex_voice::orb::{size_points, Frame, Look, Pane};

mod draw;
mod motion;
mod place;

use draw::Painter;
use motion::Motion;

/// Lo que se espera a la interfaz desde los hilos del motor.
const PATIENCE: Duration = Duration::from_secs(10);
/// Cada cuánto se dibuja. Con menos movimiento solo cambia el brillo.
const BEAT: Duration = Duration::from_millis(16);
const CALM: Duration = Duration::from_millis(100);

enum Order { Create(wait::Sender<Result<(), String>>), Show(Look, wait::Sender<()>), Frame(Frame), Hide, Destroy }

pub struct Floating { orders: mpsc::UnboundedSender<Order>, exists: Arc<AtomicBool> }

impl Floating {
    fn send(&self, order: Order) { let _ = self.orders.send(order); }
}

impl Pane for Floating {
    fn exists(&self) -> bool { self.exists.load(Ordering::SeqCst) }

    fn create(&self) -> Result<(), String> {
        if self.exists() { return Ok(()); }
        let (done, made) = wait::channel();
        self.send(Order::Create(done));
        made.recv_timeout(PATIENCE).unwrap_or_else(|_| Err("La ventana de la esfera tardó demasiado en abrirse.".into()))
    }

    fn show(&self, look: &Look) {
        let (done, shown) = wait::channel();
        self.send(Order::Show(look.clone(), done));
        let _ = shown.recv_timeout(PATIENCE);
    }

    fn frame(&self, frame: Frame) { self.send(Order::Frame(frame)); }
    fn hide(&self) { self.send(Order::Hide); }
    fn destroy(&self) { self.send(Order::Destroy); }
}

/// Pone en marcha la tarea que lleva la ventana. Mientras no se crea, solo espera.
pub fn start(cx: &mut App) -> Arc<dyn Pane> {
    let (orders, mut asked) = mpsc::unbounded_channel();
    let exists = Arc::new(AtomicBool::new(false));
    let pane = Floating { orders, exists: exists.clone() };
    cx.spawn(async move |cx| {
        let mut ball: Option<(WindowHandle<Ball>, place::Handle)> = None;
        while let Some(order) = asked.recv().await {
            match order {
                Order::Create(done) => {
                    let made = match ball { Some(_) => Ok(()), None => open(cx).await.map(|made| ball = Some(made)) };
                    exists.store(ball.is_some(), Ordering::SeqCst);
                    let _ = done.send(made);
                }
                Order::Show(look, done) => {
                    if let Some((ball, own)) = ball {
                        // La de trex: la esfera sale en su misma pantalla.
                        let trex = cx.update(|cx| cx.windows()).into_iter().find(|window| window.window_id() != ball.window_id());
                        let trex = trex.and_then(|trex| trex.update(cx, |_, window, _| place::handle(window)).ok().flatten());
                        let side = place::show(own, &look, trex);
                        let _ = ball.update(cx, |ball, window, cx| ball.show(side, look.reduced, window, cx));
                    }
                    let _ = done.send(());
                }
                Order::Frame(frame) => if let Some((ball, _)) = ball { let _ = ball.update(cx, |ball, _, _| ball.motion.hear(frame)); },
                Order::Hide => if let Some((ball, own)) = ball { let _ = ball.update(cx, |ball, _, _| ball.motion.visible = false); place::hide(own); },
                Order::Destroy => {
                    if let Some((ball, _)) = ball.take() { let _ = ball.update(cx, |_, window, _| window.remove_window()); }
                    exists.store(false, Ordering::SeqCst);
                }
            }
        }
    }).detach();
    Arc::new(pane)
}

/// La crea escondida.
async fn open(cx: &mut AsyncApp) -> Result<(WindowHandle<Ball>, place::Handle), String> {
    let side = px(size_points("medium") as f32);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds { origin: point(px(0.), px(0.)), size: size(side, side) })), titlebar: None, focus: false, show: false, kind: WindowKind::PopUp,
        is_movable: false, is_resizable: false, is_minimizable: false, window_background: WindowBackgroundAppearance::Transparent,
        // Nunca tiene el foco: con el límite de las ventanas de fondo iría a la mitad.
        inactive_frame_interval: None, ..Default::default()
    };
    let made = cx.update(|cx| cx.open_window(options, |_, cx| cx.new(|_| Ball::default()))).await;
    let ball = made.map_err(|error| format!("No se pudo abrir la ventana de la esfera: {error}"))?;
    let own = ball.update(cx, |_, window, _| place::handle(window)).ok().flatten().ok_or("La esfera se abrió sin ventana.")?;
    place::bare(own);
    Ok((ball, own))
}

#[derive(Default)]
struct Ball {
    motion: Motion,
    /// El lado del dibujo, en píxeles de la pantalla.
    side: usize,
    painter: Option<Painter>,
    picture: Option<Arc<RenderImage>>,
    /// El anterior, que la pantalla puede estar enseñando todavía.
    last: Option<Arc<RenderImage>>,
    beat: Option<Task<()>>,
}

impl Ball {
    fn show(&mut self, side: usize, calm: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.side = side;
        self.motion.show(calm || cx.reduce_motion());
        self.beat = Some(cx.spawn_in(window, async move |ball, cx| {
            let mut before = Instant::now();
            loop {
                let begun = Instant::now();
                let elapsed = (begun - before).as_secs_f32().min(0.1);
                before = begun;
                let Ok(Some((mut painter, now, side, pace))) = ball.update(cx, |ball, _| {
                    let pace = if ball.motion.still { CALM } else { BEAT };
                    ball.motion.step(elapsed).then(|| (ball.painter.take().unwrap_or_default(), ball.motion.shown(), ball.side, pace))
                }) else { break };
                let (painter, picture) = cx.background_spawn(async move { let bytes = painter.draw(&now, side); (painter, picture(bytes, side)) }).await;
                let painted = ball.update_in(cx, |ball, window, cx| {
                    ball.painter = Some(painter);
                    ball.put(Some(picture), window);
                    cx.notify();
                });
                if painted.is_err() { return; }
                cx.background_executor().timer(pace.saturating_sub(begun.elapsed())).await;
            }
            // Se despidió del todo: no queda nada en la ventana ni en la memoria de la tarjeta gráfica.
            let _ = ball.update_in(cx, |ball, window, cx| { ball.put(None, window); ball.painter = None; cx.notify(); });
        }));
    }

    fn put(&mut self, picture: Option<Arc<RenderImage>>, window: &mut Window) {
        if let Some(old) = std::mem::replace(&mut self.last, std::mem::replace(&mut self.picture, picture)) { let _ = window.drop_image(old); }
    }
}

fn picture(bytes: Vec<u8>, side: usize) -> Arc<RenderImage> {
    Arc::new(RenderImage::new(vec![image::Frame::new(RgbaImage::from_raw(side as u32, side as u32, bytes).expect("el tamaño es el de sus píxeles"))]))
}

impl Render for Ball {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let picture = self.picture.clone();
        canvas(|_, _, _| (), move |bounds, (), window, _| { if let Some(picture) = picture { let _ = window.paint_image(bounds, bounds, Corners::default(), picture, 0, false); } }).size_full()
    }
}
