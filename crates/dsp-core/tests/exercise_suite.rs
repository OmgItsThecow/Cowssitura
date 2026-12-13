//! Deterministic unit tests for Phase 2 exercise transposition & pedagogical scoring.

use dsp_core::exercise::{
    builtin_exercises, evaluate_phrase, generate_chromatic_plan, ExerciseCategory, PhrasePoint,
};
use dsp_core::profiler::{VocalProfile, VoiceArchetype};

fn sample_baritone_profile() -> VocalProfile {
    VocalProfile {
        speaking_midi: 48.0,        // C3
        comfortable_low_midi: 43.0, // G2
        comfortable_high_midi: 65.0, // F4
        passaggio_low_midi: 59.0,   // B3
        passaggio_high_midi: 64.0,  // E4
        archetype: VoiceArchetype::Baritone,
    }
}

#[test]
fn chromatic_plan_stays_strictly_inside_safe_vocal_range_and_flags_passaggio() {
    let profile = sample_baritone_profile();
    let exercises = builtin_exercises();
    let voc = exercises
        .iter()
        .find(|e| e.id == "voc-13531-mum")
        .expect("5-tone Mum vocalise must exist");

    let plan = generate_chromatic_plan(voc, &profile);
    assert!(plan.len() >= 5, "Expected multi-step chromatic plan");
    assert!(!plan[0].use_v7_modulation, "First key uses I chord, not V7->I");
    assert!(plan[1].use_v7_modulation, "Subsequent keys use V7->I cue");

    let (seg_lo, seg_hi) = voc.semitone_bounds();
    for step in &plan {
        let min_note = step.root_midi as f32 + seg_lo;
        let max_note = step.root_midi as f32 + seg_hi;
        assert!(
            min_note >= profile.comfortable_low_midi && max_note <= profile.comfortable_high_midi,
            "Step {} (root {}) exceeded safe range: [{min_note}, {max_note}]",
            step.step_index,
            step.root_midi
        );
    }

    assert!(
        plan.iter().any(|s| s.touches_passaggio),
        "Expected upper chromatic steps to flag passaggio bridge coaching"
    );
}

#[test]
fn phrase_evaluator_rewards_vibrato_center_and_ignores_onset_grace_scoop() {
    let exercises = builtin_exercises();
    let voc = exercises
        .iter()
        .find(|e| e.id == "voc-13531-mum")
        .unwrap();

    let root = 48; // C3
    let mut points = Vec::new();
    for i in 0..120 {
        let beat = (i as f32 / 120.0) * voc.sing_beats;
        let target = voc.target_midi_at_beat(root, beat).unwrap_or(root as f32);

        // Simulate a -90c scoop during onset grace window on beat 0.0..0.15,
        // and ±50c raw vibrato oscillation whose center_midi is dead-on (+4 cents)!
        let in_grace = beat < 0.15;
        let raw = if in_grace {
            target - 0.90
        } else {
            target + 0.50 * (i as f32 * 0.6).sin()
        };
        let center = if in_grace { target - 0.80 } else { target + 0.04 };

        points.push(PhrasePoint {
            beat,
            raw_midi: Some(raw),
            center_midi: Some(center),
            clarity: 0.95,
            rms_dbfs: -22.0,
            in_grace_window: in_grace,
            is_vibrato_active: !in_grace,
            vibrato_rate_hz: 5.7,
            vibrato_extent_cents: 50.0,
        });
    }

    let fb = evaluate_phrase(voc, root, &points, false, Some(85.0));
    assert!(
        fb.corridor_percent >= 99.0,
        "Grace window scoop and vibrato should NOT penalize corridor score, got {:.1}%",
        fb.corridor_percent
    );
    assert!(fb.healthy_vibrato_detected);
    assert!(
        fb.details.iter().any(|d| d.contains("scooped up")),
        "Expected scoop feedback note"
    );
}

#[test]
fn sovt_glide_evaluates_continuity_and_smoothness() {
    let exercises = builtin_exercises();
    let siren = exercises
        .iter()
        .find(|e| e.category == ExerciseCategory::SovtGlide)
        .unwrap();

    let root = 48;
    let mut smooth_pts = Vec::new();
    for i in 0..100 {
        let beat = (i as f32 / 100.0) * siren.sing_beats;
        let target = siren.target_midi_at_beat(root, beat).unwrap_or(48.0);
        smooth_pts.push(PhrasePoint {
            beat,
            raw_midi: Some(target),
            center_midi: Some(target),
            clarity: 0.94,
            rms_dbfs: -24.0,
            in_grace_window: false,
            is_vibrato_active: false,
            vibrato_rate_hz: 0.0,
            vibrato_extent_cents: 0.0,
        });
    }

    let fb = evaluate_phrase(siren, root, &smooth_pts, false, None);
    assert!(
        fb.smoothness_percent >= 95.0,
        "Expected high smoothness score on unbroken glide, got {:.1}%",
        fb.smoothness_percent
    );
}
