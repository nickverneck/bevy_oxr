use bevy::prelude::*;
use bevy_wxr::{Backend, Button, Tracking, XrPlugin, XrProjection, transform, wxr};
#[test]
fn capabilities() {
    assert_eq!(Backend::Auto.resolve(false, false), Ok(Backend::Disabled));
    assert_eq!(Backend::Auto.resolve(false, true), Ok(Backend::OpenXR));
    assert_eq!(Backend::Auto.resolve(true, false), Ok(Backend::WebXR));
    assert!(Backend::WebXR.resolve(false, true).is_err());
    assert_eq!(Backend::Mock.resolve(true, true), Ok(Backend::Mock));
}
#[test]
fn button_loss_and_reconnect() {
    let mut b = Button::default();
    b.update(true);
    assert!(b.just_pressed);
    b.update(true);
    assert!(b.pressed && !b.just_pressed);
    b.update(false);
    assert!(b.released && !b.pressed);
    b.update(false);
    assert!(!b.released);
    b.update(true);
    assert!(b.just_pressed);
}
#[test]
fn metre_pose() {
    let mut p = wxr::Pose::IDENTITY;
    p.position.x = -0.032;
    p.position.y = 1.55;
    let t = transform(p);
    assert_eq!(t.translation, Vec3::new(-0.032, 1.55, 0.));
    assert_eq!(*t.forward(), Vec3::NEG_Z);
}
#[test]
fn asymmetric() {
    let mut m = bevy::math::proj::perspective(1., 1., 0.05, 100.);
    m.z_axis.x = 0.13;
    let p = XrProjection::from_webxr(m, 0.05).projection_matrix;
    assert_eq!(p.z_axis.x, 0.13);
    assert_eq!(p.project_point3(Vec3::NEG_Z * 0.05).z, 1.);
    assert!(p.project_point3(Vec3::NEG_Z * 100.).z < 0.001);
}
#[test]
fn deterministic_tick() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, XrPlugin(Backend::Mock)));
    for _ in 0..9 {
        app.update();
    }
    let t = app.world().resource::<Tracking>();
    assert_eq!(t.head.unwrap().position.y, 1.6);
    assert!((t.timestamp_ms - 100.).abs() < 1e-8);
    assert!(!t.immersive);
}

#[test]
fn tracking_loss_and_exit_deactivate_extra_camera() {
    use bevy_wxr::{Eye, XrCamera};
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, XrPlugin::default()));
    app.update();
    {
        let mut state = app.world_mut().resource_mut::<Tracking>();
        state.immersive = true;
        for i in 0..2 {
            state.eyes.push(Eye {
                pose: wxr::Pose::IDENTITY,
                projection: bevy::math::proj::perspective(1., 1., 0.05, 100.).to_cols_array(),
                rect: [100 * i, 0, 100, 100],
            });
        }
    }
    app.update();
    let mut cams = app.world_mut().query::<(&Camera, &XrCamera)>();
    assert_eq!(
        cams.iter(app.world()).filter(|(c, _)| c.is_active).count(),
        2
    );
    app.world_mut().resource_mut::<Tracking>().eyes.clear();
    app.update();
    assert!(cams.iter(app.world()).all(|(c, _)| !c.is_active));
    app.world_mut().resource_mut::<Tracking>().immersive = false;
    app.update();
    for (cam, id) in cams.iter(app.world()) {
        assert_eq!(cam.is_active, id.0 == 0);
        assert!(cam.viewport.is_none());
    }
}
