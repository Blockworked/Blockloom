//! Blockloom's engine library: everything about a project that neither the
//! editor window nor the renderer owns.
//!
//! - [`scene`] is the world a project describes - actors, their looks, their
//!   bodies, the camera, 2D or 3D.
//! - [`components`] is what an actor is made of: its place, look, body and
//!   camera as separate components the runtime turns into Bevy ones, plus the
//!   custom components a project invents.
//! - [`blocks`] is the block vocabulary ([`blocks::InstructionKind`]) and its
//!   `BlockKind` impl, the hinge onto `blockstitch-core`'s document model.
//! - [`project`] is the saved document: a [`scene::World`] plus one canvas
//!   per actor, and the folder it is saved in.
//! - [`library`] is the set of project folders the Dashboard lists.
//! - [`material`] is the look beyond flat colors: surface materials, shader
//!   graphs, particles, trails and tilemaps.
//! - [`assets`] is the files inside one of those folders, which the editor's
//!   asset tray lists and the runtime loads images and fonts from.
//! - [`pack`] is that document again, as a built game carries it, and
//!   [`build`] is what lays one out: the player binary, the pack, the assets
//!   and the compiled scripts, in a folder that runs on its own.
//! - [`codegen`] compiles those same canvases into Rust instead, for a built
//!   game that runs native code rather than walking the tree.
//! - [`vm`] compiles those canvases into a flat program and runs every script
//!   cooperatively, one slice per rendered frame, emitting [`vm::Effect`]s for
//!   a host to apply. `blockloom-runtime` is that host.
//! - [`sense`] is the world state reporter blocks read, published by the host
//!   once a frame.
//! - [`sky`] is the 3D sky: its kind, where the sun and moon stand, and how
//!   much sunlight the atmosphere lets through.
//! - [`ui`] is the screen-space overlay a game builds out of blocks: what
//!   kinds of element there are, where one sits, and what a block can change.
//! - [`pipeline`] is the asset pipeline: model rigs, atlases, texture and
//!   audio compression plans, and reimport tracking.
//! - [`wire`] converts documents to and from the flat JSON shape the
//!   blockstitch frontend speaks.

#![cfg_attr(test, allow(clippy::field_reassign_with_default))]

pub mod acoustics;
pub mod agent;
pub mod ai;
pub mod android;
pub mod animation;
pub mod assets;
pub mod audibility;
pub mod blocks;
pub mod bounce;
pub mod branches;
pub mod build;
pub mod build_control;
pub mod camera2d;
pub mod captured;
pub mod celestial;
pub mod change;
#[cfg(not(target_arch = "wasm32"))]
pub mod checkout;
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
pub mod checkpoint;
pub mod checkpoint_room;
pub mod codegen;
pub mod components;
pub mod corridor;
#[cfg(not(target_arch = "wasm32"))]
pub mod crash;
pub mod creature;
pub mod creature_kit;
pub mod creature_motion;
pub mod decals;
pub mod destruction;
mod distribution;
pub mod encounter;
pub mod environment_asset;
pub mod export;
pub mod fields;
pub mod figure;
pub mod files;
pub mod finish;
pub mod fog;
pub mod foot_plant;
pub mod gaze;
pub mod grab;
pub mod hearing;
pub mod hub;
pub mod human;
pub mod input;
#[cfg(not(target_arch = "wasm32"))]
pub mod layout;
pub mod library;
pub mod light2d;
pub mod lightning;
pub mod limb;
pub mod linked;
pub mod living;
pub mod machine;
pub mod material;
pub mod material_asset;
pub mod material_flow;
pub mod matter;
pub mod movers;
pub mod nav;
pub mod normalmap;
pub mod pack;
mod pe;
pub mod physics;
pub mod physics_query;
pub mod pipeline;
pub mod planet;
pub mod player_camera;
pub mod post2d;
pub mod prefab;
pub mod private;
pub mod probe;
pub mod process;
pub mod project;
pub mod quality;
pub mod radiance2d;
pub mod reference;
pub mod registry;
pub mod resources;
pub mod rig2d;
pub mod save;
pub mod scene;
pub mod scene_components;
pub mod score;
pub mod script;
pub mod sense;
pub mod settings;
pub mod settle;
pub mod shader_lib;
pub mod simulation;
pub mod skeleton;
pub mod sky;
pub mod sound;
pub mod soundscape;
pub mod sprite2d;
pub mod sync;
pub mod systems;
pub mod terrain;
pub mod tilemap;
pub mod touch_controls;
pub mod trash;
pub mod ui;
pub mod ui_layers;
pub mod ui_space;
pub mod ui_tree;
pub mod value;
pub mod verbs;
pub mod vfs;
pub mod vfx;
pub mod vm;
pub mod vocabulary;
pub mod volume;
pub mod vr_player;
pub mod water;
pub mod weather2d;
pub mod web_build;
pub mod wind;
pub mod wire;
pub mod workbench;
pub mod worldgen;

/// Registers Blockloom's own reporter blocks with blockstitch, so a saved
/// project using them evaluates. Every entry point calls it; twice is fine.
pub fn init() {
    value::register_blockloom_operators();
}

pub mod cinematic;
pub mod cloud_layers;
pub mod clouds;
pub mod director;
pub mod locale;

pub mod multiplayer;
