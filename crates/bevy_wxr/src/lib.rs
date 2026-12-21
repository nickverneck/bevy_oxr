//! Bevy adapter. Browser objects stay in the main-thread runner.
use bevy::prelude::*;

/// Common imports for applications. Use `bevy_wxr::app` for native OpenXR setup.
pub mod prelude {
    pub use crate::Button as XrButton;
    pub use crate::{
        Backend, Controller, Head, SelectChanged, Tracking, XrCamera, XrPlugin, XrRig,
    };
}
pub use bevy_mod_xr::camera::{XrCamera, XrProjection};
pub use wxr;
#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(all(feature = "bevy_mod_openxr", not(target_arch = "wasm32")))]
pub mod native;
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Resource)]
pub enum Backend {
    #[default]
    Auto,
    WebXR,
    OpenXR,
    Mock,
    Disabled,
}
impl Backend {
    pub fn resolve(self, web: bool, native: bool) -> Result<Self, &'static str> {
        match self {
            Self::Auto if web => Ok(Self::WebXR),
            Self::Auto if native => Ok(Self::OpenXR),
            Self::Auto => Ok(Self::Disabled),
            Self::OpenXR if !native => Err("OpenXR unavailable; launch the native OpenXR example"),
            Self::WebXR if !web => Err("WebXR unavailable"),
            x => Ok(x),
        }
    }
}
#[derive(Component)]
pub struct XrRig;
#[derive(Component)]
pub struct Head;
#[derive(Component)]
pub struct Controller(pub wxr::Handedness);
#[derive(Component, Default, Clone, Copy, Debug, PartialEq)]
pub struct Button {
    pub pressed: bool,
    pub just_pressed: bool,
    pub released: bool,
}
impl Button {
    pub fn update(&mut self, down: bool) {
        self.just_pressed = down && !self.pressed;
        self.released = !down && self.pressed;
        self.pressed = down;
    }
}
#[derive(Message, Clone, Copy)]
pub struct SelectChanged(pub wxr::Handedness, pub bool);
#[derive(Resource, Default)]
pub struct Tracking {
    pub details: Vec<SourceDetails>,
    pub pulses: Vec<(wxr::InputId, f32, std::time::Duration)>,
    pub head: Option<wxr::Pose>,
    pub inputs: Vec<wxr::InputSource>,
    pub immersive: bool,
    pub timestamp_ms: f64,
    pub eyes: Vec<Eye>,
}
pub struct SourceDetails {
    pub id: wxr::InputId,
    pub grip_valid: bool,
    pub aim_valid: bool,
    pub squeeze: f32,
}
pub struct Eye {
    pub pose: wxr::Pose,
    pub projection: [f32; 16],
    pub rect: [u32; 4],
}
pub fn transform(p: wxr::Pose) -> Transform {
    Transform::from_translation(Vec3::from_array(p.position.to_array()))
        .with_rotation(Quat::from_array(p.orientation.to_array()))
}
#[derive(Default)]
pub struct XrPlugin(pub Backend);
impl Plugin for XrPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(self.0)
            .init_resource::<Tracking>()
            .add_message::<SelectChanged>()
            .add_systems(Startup, rig)
            .add_systems(PreUpdate, (mock, apply_tracking, update_inputs).chain());
        #[cfg(target_arch = "wasm32")]
        browser::install(app);
        #[cfg(not(target_arch = "wasm32"))]
        if let Err(e) = self.0.resolve(false, false) {
            warn!("{e}; using desktop");
        }
    }
}
fn rig(mut c: Commands) {
    c.spawn((XrRig, Transform::default(), Visibility::default()))
        .with_children(|rig| {
            rig.spawn((Head, Transform::default()));
            for i in 0..2 {
                rig.spawn((
                    XrCamera(i),
                    Camera {
                        order: i as isize,
                        is_active: i == 0,
                        ..default()
                    },
                    Msaa::Off,
                    bevy::core_pipeline::tonemapping::Tonemapping::None,
                    bevy::core_pipeline::tonemapping::DebandDither::Disabled,
                ));
            }
            for hand in [wxr::Handedness::Left, wxr::Handedness::Right] {
                rig.spawn((
                    Controller(hand),
                    Button::default(),
                    Transform::default(),
                    Visibility::Hidden,
                ));
            }
        });
}
fn mock(mode: Res<Backend>, mut t: ResMut<Tracking>) {
    if *mode == Backend::Mock {
        let mut pose = wxr::Pose::IDENTITY;
        pose.position.y = 1.6;
        t.head = Some(pose);
        t.timestamp_ms += 1000. / 90.;
    }
}
fn apply_tracking(
    t: Res<Tracking>,
    mut eyes: Query<(&XrCamera, &mut Camera, &mut Projection, &mut Transform)>,
    mut head: Query<&mut Transform, (With<Head>, Without<XrCamera>)>,
) {
    if let Some(p) = t.head {
        for mut h in &mut head {
            *h = transform(p);
        }
    }
    for (id, mut cam, mut proj, mut pose) in &mut eyes {
        if !t.immersive {
            cam.is_active = id.0 == 0;
            if cam.viewport.take().is_some() {
                *proj = Projection::default();
            }
            *pose = t
                .head
                .map(transform)
                .unwrap_or(Transform::from_xyz(0., 1.6, 0.));
            continue;
        }
        let Some(view) = t.eyes.get(id.0 as usize) else {
            cam.is_active = false;
            continue;
        };
        let [x, y, w, h] = view.rect;
        cam.is_active = true;
        cam.viewport = Some(bevy::camera::Viewport {
            physical_position: UVec2::new(x, y),
            physical_size: UVec2::new(w, h),
            ..default()
        });
        let next = XrProjection::from_webxr(Mat4::from_cols_array(&view.projection), 0.05);
        if let Projection::Custom(custom) = &mut *proj
            && let Some(old) = custom.get_mut::<XrProjection>()
        {
            *old = next;
        } else {
            *proj = Projection::custom(next);
        }

        *pose = transform(view.pose);
    }
}
fn update_inputs(
    t: Res<Tracking>,
    mut controllers: Query<(&Controller, &mut Transform, &mut Visibility, &mut Button)>,
    mut events: MessageWriter<SelectChanged>,
) {
    for (hand, mut pose, mut vis, mut button) in &mut controllers {
        let src = t
            .inputs
            .iter()
            .find(|s| s.handedness == hand.0 && s.tracked);
        *vis = if let Some(s) = src {
            if t.details.iter().any(|d| d.id == s.id && d.grip_valid) {
                *pose = transform(s.grip);
                Visibility::Inherited
            } else {
                Visibility::Hidden
            }
        } else {
            Visibility::Hidden
        };
        button.update(src.is_some_and(|s| s.buttons.select));
        if button.just_pressed || button.released {
            events.write(SelectChanged(hand.0, button.pressed));
        }
    }
}

/// Configure graphics before RenderPlugin runs. Browser capability discovery
/// finishes asynchronously in the host. Static assets do not use .meta files.
pub fn app(backend: Backend) -> App {
    let mut app = App::new();
    #[cfg(all(feature = "bevy_mod_openxr", not(target_arch = "wasm32")))]
    if matches!(backend, Backend::Auto | Backend::OpenXR) {
        app.insert_resource(backend)
            .add_plugins(bevy_mod_openxr::add_xr_plugins(DefaultPlugins));
        native::install(&mut app);
        return app;
    }
    app.add_plugins((
        DefaultPlugins.set(AssetPlugin {
            meta_check: bevy::asset::AssetMetaCheck::Never,
            ..default()
        }),
        XrPlugin(backend),
    ));
    app
}
