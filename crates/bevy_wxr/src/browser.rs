use super::*;
use bevy::{
    app::PluginsState,
    window::{
        PrimaryWindow, RawHandleWrapper, RawHandleWrapperHolder, WindowResized, WindowWrapper,
    },
};
use js_sys::{Array, Reflect};
use raw_window_handle::*;
use wasm_bindgen::prelude::*;
use wxr_webxr::FrameSampler;

// The host keeps canvas[data-raw-handle=1] in the document for the lifetime of App.
struct Canvas;
impl HasWindowHandle for Canvas {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        // SAFETY: the document owns the canvas for the entire lifetime of this wrapper.
        Ok(unsafe { WindowHandle::borrow_raw(WebWindowHandle::new(1).into()) })
    }
}
impl HasDisplayHandle for Canvas {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Ok(DisplayHandle::web())
    }
}
fn set(o: &JsValue, k: &str, v: impl Into<JsValue>) {
    Reflect::set(o, &k.into(), &v.into()).unwrap_throw();
}
fn pose_array(p: wxr::Pose) -> Array {
    p.position
        .to_array()
        .into_iter()
        .chain(p.orientation.to_array())
        .map(JsValue::from)
        .collect()
}
// Keep aggregate evidence without storing a history of physical poses.
#[derive(Default)]
struct HandActivity {
    frames: u32,
    grip_frames: u32,
    trigger: f32,
    squeeze: f32,
    stick: f32,
    haptics: bool,
    pulses: u32,
}

fn record_activity(hands: &mut [HandActivity; 2], t: &Tracking) {
    for input in &t.inputs {
        let hand = match input.handedness {
            wxr::Handedness::Left => &mut hands[0],
            wxr::Handedness::Right => &mut hands[1],
            _ => continue,
        };
        hand.frames += 1;
        hand.trigger = hand.trigger.max(input.axes.trigger);
        hand.stick = hand.stick.max(input.axes.thumbstick.abs().max_element());
        hand.haptics |= input.haptics;
        hand.pulses += t.pulses.iter().filter(|(id, _, _)| *id == input.id).count() as u32;
        if let Some(d) = t.details.iter().find(|d| d.id == input.id) {
            hand.squeeze = hand.squeeze.max(d.squeeze);
            hand.grip_frames += u32::from(d.grip_valid);
        }
    }
}

fn publish_activity(report: &JsValue, hands: &[HandActivity; 2]) {
    let summary = js_sys::Object::new();
    for (name, h) in ["left", "right"].into_iter().zip(hands) {
        let obj = js_sys::Object::new();
        set(&obj, "sourceSamples", h.frames);
        set(&obj, "validGripSamples", h.grip_frames);
        set(&obj, "maxTrigger", h.trigger);
        set(&obj, "maxSqueeze", h.squeeze);
        set(&obj, "maxAbsStickAxis", h.stick);
        set(&obj, "hapticsAdvertised", h.haptics);
        set(&obj, "pulseRequests", h.pulses);
        set(&summary, name, obj);
    }
    set(report, "inputSummary", summary);
}

fn diagnostics(report: &JsValue, t: &Tracking) {
    set(
        report,
        "eyePoses",
        t.eyes.iter().map(|e| pose_array(e.pose)).collect::<Array>(),
    );
    set(
        report,
        "squeeze",
        t.details
            .iter()
            .map(|d| JsValue::from(d.squeeze))
            .collect::<Array>(),
    );
    set(report, "head", t.head.map(pose_array).unwrap_or_default());
    set(
        report,
        "projections",
        t.eyes
            .iter()
            .map(|e| {
                e.projection
                    .into_iter()
                    .map(JsValue::from)
                    .collect::<Array>()
            })
            .collect::<Array>(),
    );
    set(
        report,
        "controllers",
        t.inputs
            .iter()
            .map(|i| pose_array(i.grip))
            .collect::<Array>(),
    );
    set(
        report,
        "triggers",
        t.inputs
            .iter()
            .map(|i| JsValue::from(i.axes.trigger))
            .collect::<Array>(),
    );
    set(
        report,
        "sticks",
        t.inputs
            .iter()
            .map(|i| Array::of2(&i.axes.thumbstick.x.into(), &i.axes.thumbstick.y.into()))
            .collect::<Array>(),
    );
    set(report, "hands", t.inputs.iter().any(|i| i.hand));
    set(report, "haptics", t.inputs.iter().any(|i| i.haptics));
}
pub fn install(app: &mut App) {
    let world = app.world_mut();
    let (entity, holder) = world
        .query_filtered::<(Entity, &RawHandleWrapperHolder), With<PrimaryWindow>>()
        .single(world)
        .unwrap();
    let handle = RawHandleWrapper::new(&WindowWrapper::new(Canvas)).unwrap();
    *holder.0.lock().unwrap() = Some(handle.clone());
    world.entity_mut(entity).insert(handle);
    app.set_runner(move |mut app| {
        let window = web_sys::window().unwrap();
        let canvas = window
            .document()
            .unwrap()
            .query_selector(r#"canvas[data-raw-handle="1"]"#)
            .unwrap()
            .unwrap()
            .dyn_into::<web_sys::HtmlCanvasElement>()
            .unwrap();
        let report = Reflect::get(&window, &"report".into()).unwrap();
        let backend = *app.world().resource::<Backend>();
        set(&report, "requested", format!("{backend:?}"));
        let mut sampler = FrameSampler::default();
        let mut ready = false;
        let mut buttons = app.world_mut().query::<&Button>();
        let mut sample_index = 0;
        let mut hands = Default::default();
        let detailed = Reflect::get(&report, &"embedded".into())
            .unwrap()
            .is_truthy();
        let tick = Closure::<dyn FnMut(JsValue, JsValue, JsValue, f64)>::new(
            move |frame: JsValue, space: JsValue, layer: JsValue, time: f64| {
                if !ready {
                    if app.plugins_state() == PluginsState::Adding {
                        return;
                    }
                    app.finish();
                    app.cleanup();
                    ready = true;
                }
                let world = app.world_mut();
                let (w, h) = (canvas.width(), canvas.height());
                let mut win = world.get_mut::<Window>(entity).unwrap();
                if win.physical_size() != UVec2::new(w, h) {
                    win.resolution.set_physical_resolution(w, h);
                    world.write_message(WindowResized {
                        window: entity,
                        width: w as f32,
                        height: h as f32,
                    });
                }
                {
                    let mut t = world.resource_mut::<Tracking>();
                    if frame.is_null() && t.immersive {
                        publish_activity(&report, &hands);
                        hands = Default::default();
                        sampler = FrameSampler::default();
                    }
                    t.immersive = !frame.is_null();
                    if backend != Backend::Mock {
                        t.timestamp_ms = time;
                    }
                    if t.immersive {
                        sampler
                            .sample(
                                frame.unchecked_ref(),
                                space.unchecked_ref(),
                                layer.unchecked_ref(),
                            )
                            .unwrap_throw();
                    }
                    t.head = sampler.head;
                    t.inputs.clone_from(&sampler.inputs);
                    t.details.clear();
                    for i in &sampler.inputs {
                        if let Some(d) = sampler.details(i.id) {
                            t.details.push(SourceDetails {
                                id: i.id,
                                grip_valid: d.grip_valid,
                                aim_valid: d.aim_valid,
                                squeeze: d.squeeze,
                            });
                        }
                    }
                    t.eyes.clear();
                    for v in &sampler.views {
                        let [x, y, width, height] = v.viewport;
                        if x < 0 || y < 0 || x + width > w as i32 || y + height > h as i32 {
                            wasm_bindgen::throw_str("XR viewport outside surface")
                        }
                        t.eyes.push(Eye {
                            pose: v.pose,
                            projection: v.projection,
                            rect: [
                                x as u32,
                                h - (y + height) as u32,
                                width as u32,
                                height as u32,
                            ],
                        });
                    }
                }
                app.update();
                let mut t = app.world_mut().resource_mut::<Tracking>();
                if t.immersive {
                    record_activity(&mut hands, &t);
                }
                for (id, strength, duration) in t.pulses.drain(..) {
                    if let Some(promise) = sampler.pulse(id, strength, duration) {
                        wasm_bindgen_futures::spawn_local(async move {
                            if let Err(err) = wasm_bindgen_futures::JsFuture::from(promise).await {
                                warn!("Haptic feedback failed {err:?}");
                            }
                        });
                    }
                }
                if t.immersive {
                    set(&report, "views", t.eyes.len() as u32);
                    if detailed || sample_index == 0 {
                        publish_activity(&report, &hands);
                        diagnostics(&report, &t);
                        set(
                            &report,
                            "pressed",
                            buttons.iter(app.world()).filter(|b| b.pressed).count() as u32,
                        );
                    }
                    sample_index = (sample_index + 1) % 30;
                } else {
                    sample_index = 0;
                }
            },
        );
        set(&window, "xrTick", tick.into_js_value());
        AppExit::Success
    });
}
