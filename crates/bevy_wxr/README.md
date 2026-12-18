# bevy_wxr

Use one Bevy application for desktop, WebXR and optional native OpenXR. The adapter owns the rig, camera projection and input translation. WXR supplies the portable poses and WebXR sampler. Bevy Mod OpenXR still owns native Vulkan initialization and session timing. The adapter never starts a second native session.

```rust
use bevy::prelude::*;
use bevy_wxr::prelude::*;

fn main() {
    bevy_wxr::app(Backend::Auto)
        .add_systems(Startup, setup)
        .run();
}

fn setup(mut commands: Commands, mut meshes: ResMut<Assets<Mesh>>,
         mut materials: ResMut<Assets<StandardMaterial>>) {
    commands.spawn((
        Mesh3d(meshes.add(Cuboid::from_length(0.5))),
        MeshMaterial3d(materials.add(StandardMaterial { unlit: true, ..default() })),
        Transform::from_xyz(0., 1.55, -2.),
    ));
}
```

Add bevy_wxr from this Git repository at a pinned revision. The example also needs Bevy 0.20.1 with bevy_pbr enabled. For native desktop use bevy_winit and a window system feature such as x11. For native OpenXR enable bevy_wxr/bevy_mod_openxr. The helper installs the OpenXR plugin group before Bevy selects a GPU. For a custom desktop or web app, install XrPlugin after DefaultPlugins. The rig supplies cameras. Use Tracking and SelectChanged in Update. The crate re-exports wxr.

## Web host

Keep winit disabled for wasm32-unknown-unknown. Use the webgl2 backend. Build with wasm-bindgen --target web and serve its output on localhost or HTTPS. Copy both files in this crate's web directory alongside the HTML. With a Git dependency, the manifest_path for bevy_wxr in cargo metadata --format-version 1 identifies the source directory. Keep runtime.js and blit.js together. Use one canvas per page.

```html
<button id="enter" disabled>Enter VR</button>
<button id="exit" disabled>Exit VR</button>
<canvas width="960" height="540"></canvas>
<script type="module">
  import init from "./pkg/hello.js";
  import { startXR } from "./runtime.js";
  await startXR({init, enter: document.querySelector("#enter"), leave: document.querySelector("#exit")});
</script>
```

The host initializes WebGL before WASM. It calls requestSession on click, transfers scheduling from the desktop to the session, then restores the desktop on end. The single-window runner uses window.xrTick and window.report. Optional startXR settings include space, scale, debug, status, onError and report. Keep emulator injection, diagnostics UI and application assets outside this crate.

## Checks

```sh
cargo test --locked -p bevy_wxr
cargo check --locked -p bevy_wxr --features bevy_mod_openxr
cargo check --locked -p bevy_wxr --target wasm32-unknown-unknown
```

The runtime tests cover selection, input edges, mock timing, metre coordinates, asymmetric reverse-Z and camera cleanup. Native session and hardware verification remain separate.
