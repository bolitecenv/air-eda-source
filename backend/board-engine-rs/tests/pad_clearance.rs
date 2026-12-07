use board_engine_rs::common::pad_geometry::Land;

#[test]
fn a_rotated_triangular_pad_keeps_its_clear_corner() {
    for angle in [0.0, 90.0, 170.0, -35.0] {
        let pad = Land::new(8.0, 16.0, 6.0, 8.0, "right_triangle", 0.0, angle);
        let corner = pad.world((3.0, 4.0));
        let via = Land::new(corner.0, corner.1, 2.0, 2.0, "circle", 0.0, 0.0);
        assert!((pad.gap(via) - 3.8).abs() < 1e-9);
    }
}
