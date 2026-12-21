//! Bridge the existing Bevy OpenXR session to WXR data without a second frame loop.
use crate::{
    Button, Controller, Head, SelectChanged, SourceDetails, Tracking, transform, update_inputs,
};
use bevy::prelude::*;
use bevy_mod_openxr::{
    action_binding::{OxrSendActionBindings, OxrSuggestActionBinding},
    action_set_attaching::OxrAttachActionSet,
    action_set_syncing::{OxrActionSetSyncSet, OxrSyncActionSet},
    openxr_session_running,
    resources::{OxrFrameState, OxrInstance, Pipelined},
    session::OxrSession,
};
use bevy_mod_xr::{
    session::{XrPreDestroySession, XrSessionCreated, XrTracker},
    spaces::{XrPrimaryReferenceSpace, XrSpace},
};
use openxr as xr;

const HANDS: [wxr::Handedness; 2] = [wxr::Handedness::Left, wxr::Handedness::Right];

/// Call once after installing bevy_mod_openxr::add_xr_plugins.
pub fn install(app: &mut App) {
    app.init_resource::<Tracking>()
        .add_message::<SelectChanged>()
        .add_systems(Startup, setup)
        .add_systems(XrSessionCreated, attach)
        .add_systems(OxrSendActionBindings, bind)
        .add_systems(XrPreDestroySession, cleanup)
        .add_systems(PostUpdate, pulse.run_if(openxr_session_running))
        .add_systems(
            PreUpdate,
            (
                sync.before(OxrActionSetSyncSet)
                    .run_if(openxr_session_running),
                (
                    clear,
                    read.run_if(openxr_session_running),
                    apply_head,
                    update_inputs,
                )
                    .chain()
                    .after(OxrActionSetSyncSet),
            ),
        );
}

#[derive(Resource)]
struct Actions {
    set: xr::ActionSet,
    paths: [xr::Path; 2],
    grip: xr::Action<xr::Posef>,
    aim: xr::Action<xr::Posef>,
    select: xr::Action<bool>,
    trigger: xr::Action<f32>,
    squeeze: xr::Action<f32>,
    stick: xr::Action<xr::Vector2f>,
    click: xr::Action<bool>,
    haptic: xr::Action<xr::Haptic>,
    outputs: [xr::Path; 2],
}

impl Actions {
    fn new(instance: &OxrInstance) -> xr::Result<Self> {
        let paths = [
            instance.string_to_path("/user/hand/left")?,
            instance.string_to_path("/user/hand/right")?,
        ];
        let set = instance.create_action_set("xr_bridge", "XR bridge", 0)?;
        Ok(Self {
            grip: set.create_action("grip", "Grip pose", &paths)?,
            aim: set.create_action("aim", "Aim pose", &paths)?,
            select: set.create_action("select", "Select", &paths)?,
            trigger: set.create_action("trigger", "Trigger", &paths)?,
            squeeze: set.create_action("squeeze", "Squeeze", &paths)?,
            stick: set.create_action("stick", "Thumbstick", &paths)?,
            click: set.create_action("click", "Thumbstick click", &paths)?,
            haptic: set.create_action("buzz", "Haptic pulse", &paths)?,
            outputs: [
                instance.string_to_path("/user/hand/left/output/haptic")?,
                instance.string_to_path("/user/hand/right/output/haptic")?,
            ],
            paths,
            set,
        })
    }
}

fn setup(mut c: Commands, instance: Option<Res<OxrInstance>>) {
    c.spawn((Head, Transform::default(), XrTracker));
    for hand in HANDS {
        c.spawn((
            Controller(hand),
            Button::default(),
            Transform::default(),
            Visibility::Hidden,
            XrTracker,
        ));
    }
    if let Some(instance) = instance {
        match Actions::new(&instance) {
            Ok(actions) => c.insert_resource(actions),
            Err(err) => warn!("OpenXR input unavailable: {err}"),
        }
    } else {
        warn!("OpenXR initialization failed, using desktop camera");
        c.spawn((Camera3d::default(), Transform::from_xyz(0., 1.6, 0.)));
    }
}

fn bind(actions: Option<Res<Actions>>, mut out: MessageWriter<OxrSuggestActionBinding>) {
    let Some(a) = actions else { return };
    for profile in [
        "/interaction_profiles/khr/simple_controller",
        "/interaction_profiles/oculus/touch_controller",
        "/interaction_profiles/valve/index_controller",
    ] {
        let mut suggest = |action, suffix: &str| {
            out.write(OxrSuggestActionBinding {
                action,
                interaction_profile: profile.into(),
                bindings: ["left", "right"]
                    .map(|side| format!("/user/hand/{side}/{suffix}").into())
                    .into(),
            });
        };
        suggest(a.haptic.as_raw(), "output/haptic");
        suggest(a.grip.as_raw(), "input/grip/pose");
        suggest(a.aim.as_raw(), "input/aim/pose");
        if profile.ends_with("simple_controller") {
            suggest(a.select.as_raw(), "input/select/click");
        } else {
            suggest(a.trigger.as_raw(), "input/trigger/value");
            suggest(a.squeeze.as_raw(), "input/squeeze/value");
            suggest(a.stick.as_raw(), "input/thumbstick");
            suggest(a.click.as_raw(), "input/thumbstick/click");
        }
    }
}

#[derive(Resource)]
struct Spaces {
    profiles: [xr::Path; 2],
    haptics: [bool; 2],
    view: Option<XrSpace>,
    hands: [[Option<XrSpace>; 2]; 2],
}

fn attach(
    mut c: Commands,
    session: Res<OxrSession>,
    actions: Option<Res<Actions>>,
    mut out: MessageWriter<OxrAttachActionSet>,
) {
    let mut spaces = Spaces {
        profiles: [xr::Path::NULL; 2],
        haptics: [false; 2],
        view: session
            .create_reference_space(xr::ReferenceSpaceType::VIEW, Isometry3d::IDENTITY)
            .inspect_err(|err| warn!("Creating OpenXR head space: {err}"))
            .ok()
            .map(|v| v.0),
        hands: [[None; 2]; 2],
    };
    if let Some(a) = actions {
        out.write(OxrAttachActionSet(a.set.clone()));
        spaces.hands = a.paths.map(|path| {
            [&a.grip, &a.aim].map(|action| {
                session
                    .create_action_space(action, path, Isometry3d::IDENTITY)
                    .inspect_err(|err| warn!("Creating OpenXR space: {err}"))
                    .ok()
            })
        });
    }
    c.insert_resource(spaces);
}

fn cleanup(mut c: Commands, session: Res<OxrSession>, spaces: Option<Res<Spaces>>) {
    if let Some(s) = spaces {
        for space in s.hands.into_iter().flatten().flatten().chain(s.view) {
            if let Err(err) = session.destroy_space(space) {
                warn!("Destroying OpenXR space: {err}");
            }
        }
        c.remove_resource::<Spaces>();
    }
}

fn sync(actions: Option<Res<Actions>>, mut out: MessageWriter<OxrSyncActionSet>) {
    if let Some(a) = actions {
        out.write(OxrSyncActionSet(a.set.clone()));
    }
}

fn clear(mut t: ResMut<Tracking>) {
    t.inputs.clear();
    t.details.clear();
    t.pulses.clear();
    t.head = None;
    t.immersive = false;
}

fn apply_head(t: Res<Tracking>, mut head: Query<&mut Transform, With<Head>>) {
    if let Some(pose) = t.head {
        for mut h in &mut head {
            *h = transform(pose);
        }
    }
}

fn read(
    mut t: ResMut<Tracking>,
    session: Res<OxrSession>,
    frame: Option<Res<OxrFrameState>>,
    base: Option<Res<XrPrimaryReferenceSpace>>,
    spaces: Option<ResMut<Spaces>>,
    pipelined: Option<Res<Pipelined>>,
    actions: Option<Res<Actions>>,
) {
    let (Some(frame), Some(base), Some(mut spaces)) = (frame, base, spaces) else {
        return;
    };
    // Match Bevy Mod OpenXR's main-world view prediction.
    let time = if pipelined.is_some() {
        xr::Time::from_nanos(
            frame
                .predicted_display_time
                .as_nanos()
                .saturating_add(frame.predicted_display_period.as_nanos()),
        )
    } else {
        frame.predicted_display_time
    };
    t.immersive = true;
    t.timestamp_ms = time.as_nanos() as f64 / 1e6;
    let locate = |space: Option<XrSpace>| {
        let location = session.locate_space(&space?, &base, time).ok()?;
        use xr::SpaceLocationFlags as Flags;
        if !location.location_flags.contains(
            Flags::ORIENTATION_VALID
                | Flags::POSITION_VALID
                | Flags::ORIENTATION_TRACKED
                | Flags::POSITION_TRACKED,
        ) {
            return None;
        }
        let xr::Posef {
            position: p,
            orientation: q,
        } = location.pose;
        Some(wxr::Pose {
            position: wxr::glam::Vec3::new(p.x, p.y, p.z),
            orientation: wxr::glam::Quat::from_xyzw(q.x, q.y, q.z, q.w),
        })
    };
    t.head = locate(spaces.view);
    let Some(a) = actions else { return };
    // Query bound output paths only on profile changes.
    let profiles = a.paths.map(|path| {
        session
            .current_interaction_profile(path)
            .unwrap_or(xr::Path::NULL)
    });
    if profiles != spaces.profiles {
        spaces.profiles = profiles;
        let bound = a.haptic.bound_sources(&session).unwrap_or_default();
        spaces.haptics = a.outputs.map(|path| bound.contains(&path));
    }
    for (i, path) in a.paths.into_iter().enumerate() {
        let [grip, aim] = std::array::from_fn(|slot| {
            let action = [&a.grip, &a.aim][slot];
            if action.is_active(&session, path).unwrap_or(false) {
                locate(spaces.hands[i][slot])
            } else {
                None
            }
        });
        if grip.is_none() && aim.is_none() {
            continue;
        }
        let id = wxr::InputId::new(i as u32);
        let value = |action: &xr::Action<f32>| {
            action
                .state(&session, path)
                .ok()
                .filter(|s| s.is_active)
                .map_or(0., |s| s.current_state)
        };
        let pressed = |action: &xr::Action<bool>| {
            action
                .state(&session, path)
                .is_ok_and(|s| s.is_active && s.current_state)
        };
        let trigger = value(&a.trigger);
        let squeeze = value(&a.squeeze);
        let mut axes = wxr::Axes {
            trigger,
            ..default()
        };
        if let Ok(state) = a.stick.state(&session, path)
            && state.is_active
        {
            axes.thumbstick = wxr::glam::Vec2::new(state.current_state.x, -state.current_state.y);
        }
        t.details.push(SourceDetails {
            id,
            grip_valid: grip.is_some(),
            aim_valid: aim.is_some(),
            squeeze,
        });
        t.inputs.push(wxr::InputSource {
            id,
            handedness: HANDS[i],
            target_ray_mode: default(),
            hand: false,
            haptics: spaces.haptics[i],
            skip_rendering: false,
            emulated_position: false,
            grip: grip.unwrap_or_default(),
            aim: aim.unwrap_or_default(),
            motion: None,
            tracked: true,
            held: None,
            buttons: wxr::Buttons {
                select: pressed(&a.select) || trigger > 0.5,
                squeeze: squeeze > 0.5,
                thumbstick_click: pressed(&a.click),
                ..default()
            },
            axes,
        });
    }
}

fn pulse(
    mut t: ResMut<Tracking>,
    session: Res<OxrSession>,
    actions: Option<Res<Actions>>,
    spaces: Option<Res<Spaces>>,
) {
    let (Some(a), Some(s)) = (actions, spaces) else {
        return;
    };
    for (id, amplitude, duration) in t.pulses.drain(..) {
        let index = id.get() as usize;
        if s.haptics.get(index) != Some(&true) || !amplitude.is_finite() || duration.is_zero() {
            continue;
        }
        let vibration = xr::HapticVibration::new()
            .frequency(xr::FREQUENCY_UNSPECIFIED)
            .duration(xr::Duration::from_nanos(
                i64::try_from(duration.as_nanos()).unwrap_or(i64::MAX),
            ))
            .amplitude(amplitude.clamp(0., 1.));
        if let Err(err) = a
            .haptic
            .apply_feedback(&session, a.paths[index], &vibration)
        {
            warn!("OpenXR pulse failed: {err}");
        }
    }
}
