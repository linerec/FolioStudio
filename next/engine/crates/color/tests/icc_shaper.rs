use folio_color::icc::{D50, Profile};
use moxcms::ColorProfile;

#[test]
fn gray_shaper_uses_relative_luminance_and_clips_before_inversion() {
    let bytes = ColorProfile::new_gray_with_gamma(2.0).encode().unwrap();
    let profile = Profile::parse(&bytes).unwrap();

    let xyz = profile.to_xyz(&[0.5]);
    for i in 0..3 {
        assert!((xyz[i] - D50[i] * 0.25).abs() < 1e-9);
    }
    for (y, expected) in [(-1.0, 0.0), (0.25, 0.5), (2.0, 1.0)] {
        let gray = profile.from_xyz_gray([0.1, y, 0.9]).unwrap();
        assert!((gray - expected).abs() < 1e-9);
    }
    assert!(profile.from_xyz(xyz).is_none());
    assert!(profile.from_xyz_shaper(xyz).is_none());
    assert!(profile.matrix_shaper().is_none());
}

#[test]
fn rgb_shaper_uses_each_matrix_column_and_inverts_each_curve() {
    let bytes = ColorProfile::new_srgb().encode().unwrap();
    let profile = Profile::parse(&bytes).unwrap();
    let shaper = profile.matrix_shaper().unwrap();

    for channel in 0..3 {
        let mut device = [0.0; 3];
        device[channel] = 128.0 / 255.0;
        let xyz = profile.to_xyz(&device);
        let recovered = profile.from_xyz_shaper(xyz).unwrap();
        for i in 0..3 {
            assert!((xyz[i] - shaper.matrix[i][channel] * shaper.lin[channel][128]).abs() < 1e-12);
            assert!((recovered[i] - device[i]).abs() < 1e-9);
        }
        assert!(profile.from_xyz_gray(xyz).is_none());
    }
}
