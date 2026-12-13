use folio_color::{ColorConverter, Colors, ConvertSettings, ProofSpec};
use moxcms::{
    ColorProfile, DataColorSpace, LutDataType, LutStore, LutType, LutWarehouse, Matrix3d, ProfileClass,
};

/// A two-point grid on every input axis, with the same three output values at every corner.
fn constant_lut(inputs: u8, output: [u16; 3]) -> LutWarehouse {
    let ramp = [0, u16::MAX];
    LutWarehouse::Lut(LutDataType {
        num_input_channels: inputs,
        num_output_channels: 3,
        num_clut_grid_points: 2,
        matrix: Matrix3d::IDENTITY,
        num_input_table_entries: 2,
        num_output_table_entries: 2,
        input_table: LutStore::Store16(ramp.repeat(usize::from(inputs))),
        clut_table: LutStore::Store16(output.repeat(1 << inputs)),
        output_table: LutStore::Store16(ramp.repeat(3)),
        lut_type: LutType::Lut16,
    })
}

#[test]
fn rgb_swatches_use_the_matrix_while_proofing_uses_the_device_table() {
    let mut rgb = ColorProfile::new_srgb();
    let source = rgb.encode().unwrap();
    rgb.lut_b_to_a_colorimetric = Some(constant_lut(3, [0, u16::MAX, 0]));
    let destination = rgb.encode().unwrap();
    let converter = ColorConverter::new(&source, &destination, ConvertSettings::default()).unwrap();

    // RGB proofing also builds a table for the document's CMYK inks.
    let mut cmyk = ColorProfile::default();
    cmyk.profile_class = ProfileClass::OutputDevice;
    cmyk.color_space = DataColorSpace::Cmyk;
    cmyk.pcs = DataColorSpace::Xyz;
    cmyk.lut_a_to_b_colorimetric = Some(constant_lut(4, [0; 3]));
    let cmyk = cmyk.encode().unwrap();
    let spec = ProofSpec { preserve_numbers: false, ..Default::default() };
    let proof = Colors::proofed(&destination, Some(&cmyk), Some(&source), spec).unwrap();

    for input in [[255, 0, 0], [0, 0, 255]] {
        let swatch = input.map(f64::from);
        assert_eq!(converter.convert(&swatch).unwrap(), swatch);
        // The device's green, converted back to display sRGB and quantised.
        assert_eq!(proof.rgb_to_srgb(input), [1, 255, 0]);
    }
}
