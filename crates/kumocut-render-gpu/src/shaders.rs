//! Embedded WGSL shaders for `kumocut-render-gpu`.
//!
//! All 18 transition shaders are ported to WGSL from `gl-transitions` (MIT License).

use kumocut_timeline::TransitionKind;

pub const ALL_TRANSITION_KINDS: [TransitionKind; 18] = [
    TransitionKind::Crossfade,
    TransitionKind::WipeLeft,
    TransitionKind::WipeRight,
    TransitionKind::WipeUp,
    TransitionKind::WipeDown,
    TransitionKind::SlideLeft,
    TransitionKind::SlideRight,
    TransitionKind::ZoomIn,
    TransitionKind::RadialWipe,
    TransitionKind::CircleOpen,
    TransitionKind::CircleClose,
    TransitionKind::Pixelize,
    TransitionKind::DirectionalBlur,
    TransitionKind::GlitchSlice,
    TransitionKind::FlashCut,
    TransitionKind::BurnBlack,
    TransitionKind::DreamyDissolve,
    TransitionKind::SpinSwirl,
];

pub fn transition_index(kind: TransitionKind) -> usize {
    match kind {
        TransitionKind::Crossfade => 0,
        TransitionKind::WipeLeft => 1,
        TransitionKind::WipeRight => 2,
        TransitionKind::WipeUp => 3,
        TransitionKind::WipeDown => 4,
        TransitionKind::SlideLeft => 5,
        TransitionKind::SlideRight => 6,
        TransitionKind::ZoomIn => 7,
        TransitionKind::RadialWipe => 8,
        TransitionKind::CircleOpen => 9,
        TransitionKind::CircleClose => 10,
        TransitionKind::Pixelize => 11,
        TransitionKind::DirectionalBlur => 12,
        TransitionKind::GlitchSlice => 13,
        TransitionKind::FlashCut => 14,
        TransitionKind::BurnBlack => 15,
        TransitionKind::DreamyDissolve => 16,
        TransitionKind::SpinSwirl => 17,
    }
}

pub fn transition_wgsl(kind: TransitionKind) -> &'static str {
    match kind {
        TransitionKind::Crossfade => include_str!("shaders/crossfade.wgsl"),
        TransitionKind::WipeLeft => include_str!("shaders/wipe_left.wgsl"),
        TransitionKind::WipeRight => include_str!("shaders/wipe_right.wgsl"),
        TransitionKind::WipeUp => include_str!("shaders/wipe_up.wgsl"),
        TransitionKind::WipeDown => include_str!("shaders/wipe_down.wgsl"),
        TransitionKind::SlideLeft => include_str!("shaders/slide_left.wgsl"),
        TransitionKind::SlideRight => include_str!("shaders/slide_right.wgsl"),
        TransitionKind::ZoomIn => include_str!("shaders/zoom_in.wgsl"),
        TransitionKind::RadialWipe => include_str!("shaders/radial_wipe.wgsl"),
        TransitionKind::CircleOpen => include_str!("shaders/circle_open.wgsl"),
        TransitionKind::CircleClose => include_str!("shaders/circle_close.wgsl"),
        TransitionKind::Pixelize => include_str!("shaders/pixelize.wgsl"),
        TransitionKind::DirectionalBlur => include_str!("shaders/directional_blur.wgsl"),
        TransitionKind::GlitchSlice => include_str!("shaders/glitch_slice.wgsl"),
        TransitionKind::FlashCut => include_str!("shaders/flash_cut.wgsl"),
        TransitionKind::BurnBlack => include_str!("shaders/burn_black.wgsl"),
        TransitionKind::DreamyDissolve => include_str!("shaders/dreamy_dissolve.wgsl"),
        TransitionKind::SpinSwirl => include_str!("shaders/spin_swirl.wgsl"),
    }
}

pub const POST_FX_WGSL: &str = include_str!("shaders/post_fx.wgsl");
