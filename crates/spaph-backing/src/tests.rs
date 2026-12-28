use super::*;

#[test]
fn plain_names_resolve_inside_the_folder() {
    let dir = Path::new("/music/backing");
    assert_eq!(
        resolve(dir, "tenessee.flac").unwrap(),
        dir.join("tenessee.flac")
    );
    assert_eq!(
        resolve(dir, "\"we are family.flac\"").unwrap(),
        dir.join("we are family.flac")
    );
    assert_eq!(
        resolve(dir, "sub/a.flac").unwrap(),
        dir.join("sub").join("a.flac")
    );
}

#[test]
fn names_that_leave_the_folder_are_rejected() {
    let dir = Path::new("/music/backing");
    for bad in [
        "",
        "   ",
        "../x.flac",
        "a/../../x.flac",
        "/etc/passwd",
        "C:x.flac",
        "a\0b.flac",
    ] {
        assert!(resolve(dir, bad).is_err(), "{bad:?} should be rejected");
    }
}

#[test]
fn gain_and_volume_limits() {
    assert!((db_to_gain(0.0) - 1.0).abs() < 1e-6);
    assert!((db_to_gain(-6.0206) - 0.5).abs() < 1e-4);
    assert_eq!(clamp_db(-100.0), VOLUME_MIN_DB);
    assert_eq!(clamp_db(100.0), VOLUME_MAX_DB);
    assert_eq!(clamp_db(-3.0), -3.0);
}

#[test]
fn mix_block_adds_stereo_frames_with_gain() {
    let mut buffer: VecDeque<f32> = [0.5, -0.5, 0.25, 0.25].into_iter().collect();
    let mut out = [0.0f32; 4];
    let (used, stats) = mix_block(&mut buffer, &mut out, 2, 2.0);
    assert_eq!(used, 2);
    assert_eq!(out, [1.0, -1.0, 0.5, 0.5]);
    assert_eq!(stats.peak, 1.0);
    assert_eq!(stats.mean_square, (1.0 + 1.0 + 0.25 + 0.25) / 4.0);
    assert!(buffer.is_empty());
}

#[test]
fn mix_block_stops_when_the_buffer_runs_dry() {
    let mut buffer: VecDeque<f32> = [0.5, 0.5].into_iter().collect();
    let mut out = [0.0f32; 8];
    assert_eq!(mix_block(&mut buffer, &mut out, 2, 1.0).0, 1);
    assert_eq!(&out[2..], &[0.0; 6]);
}

#[test]
fn mix_block_sums_to_mono_outputs() {
    let mut buffer: VecDeque<f32> = [1.0, 0.0].into_iter().collect();
    let mut out = [0.0f32; 1];
    assert_eq!(mix_block(&mut buffer, &mut out, 1, 1.0).0, 1);
    assert_eq!(out[0], 0.5);
}

#[test]
fn transport_needs_a_loaded_track() {
    unload();
    assert!(play().is_err());
    assert!(stop().is_err());
    assert!(seek_relative(10.0).is_err());
    assert!(seek_to(10.0).is_err());
    pause();
    assert_eq!(status().state, State::Stopped);
    assert_eq!(status().duration_secs, None);
}
