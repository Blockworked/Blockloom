# bevy_oxr

OpenXR for Bevy, from https://github.com/awtterpip/bevy_oxr (MIT or Apache-2.0).
Upstream's main branch is on Bevy 0.19, so this is the Bevy 0.20 port in pull
request 212, at commit e33b525269a7bdb7016c7607d99839f94bac8ba7. Go back to the
published crates once one of their releases supports our Bevy.

Only `bevy_mod_xr` (from `crates/bevy_xr`) and `bevy_mod_openxr` (from
`crates/bevy_openxr`) are here. Changes from that commit:

- The manifests spell out versions instead of using upstream's workspace.
- The D3D12 backend is gone. It was already switched off.
- An optional `OxrProjectionFilter` supplies `XR_FB_composition_layer_settings`
  on the projection layer when the session supports it.
- Instance startup checks prerequisites for optional hand aim, room raycasts
  and scene access after intersecting the requested and available extensions.
- `init.rs` passes Bevy's `raw_vulkan_init` features, which Blockloom turns on
  (upstream issue 204).
- `XrProjection::get_frustum_corners` keeps left and right the right way round
  for negative distances, so an eye that sees further to one side keeps its sun
  shadows (upstream issue 213).
