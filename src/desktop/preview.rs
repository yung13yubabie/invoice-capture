use eframe::egui::{self, Color32, Pos2, Rect, Response, Sense, Vec2};

const INSET: f32 = 8.0;

/// Use the painted rectangle for both the texture and pointer coordinates.
/// In a justified egui layout an Image widget's response can include space
/// outside the rectangle in which it actually paints.
pub(super) fn paint(
    ui: &mut egui::Ui,
    viewport_size: Vec2,
    texture: &egui::TextureHandle,
    zoom: f32,
    sense: Sense,
) -> Option<Response> {
    let image_size = display_size(texture.size_vec2(), viewport_size, zoom)?;
    let content_size = viewport_size.max(image_size + Vec2::splat(2.0 * INSET));
    let (id, content) = ui.allocate_space(content_size);
    let image = Rect::from_center_size(content.center(), image_size);
    let response = ui.interact(image, id, sense);
    ui.painter().image(
        texture.id(),
        image,
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        Color32::WHITE,
    );
    Some(response)
}

fn display_size(pixels: Vec2, viewport: Vec2, zoom: f32) -> Option<Vec2> {
    let available = viewport - Vec2::splat(2.0 * INSET);
    if available.x <= 0.0 || available.y <= 0.0 || !available.is_finite() {
        return None;
    }
    let scale = (available.x / pixels.x).min(available.y / pixels.y);
    Some(pixels * (scale * zoom))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mock_preview_paints_inside_the_same_rect_used_for_hit_testing() {
        for (pixels, viewport) in [
            ([160, 90], Vec2::new(720.0, 260.0)),
            ([90, 160], Vec2::new(280.0, 700.0)),
            ([144, 90], Vec2::new(260.0, 420.0)),
        ] {
            for dpi in [1.0, 1.25, 1.5, 2.0] {
                let context = egui::Context::default();
                let texture = context.load_texture(
                    "synthetic-preview",
                    egui::ColorImage::filled(pixels, Color32::WHITE),
                    egui::TextureOptions::LINEAR,
                );
                let raw_input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, viewport)),
                    viewports: [(
                        egui::ViewportId::ROOT,
                        egui::ViewportInfo {
                            native_pixels_per_point: Some(dpi),
                            ..Default::default()
                        },
                    )]
                    .into_iter()
                    .collect(),
                    ..Default::default()
                };
                let mut hit_box = None;
                let output = context.run(raw_input, |context| {
                    egui::CentralPanel::default().show(context, |ui| {
                        ui.with_layout(
                            egui::Layout::top_down_justified(egui::Align::Center),
                            |ui| {
                                let available = ui.available_size();
                                let response =
                                    paint(ui, available, &texture, 1.0, Sense::drag()).unwrap();
                                let image = response.rect;
                                assert!(
                                    available.x >= image.width() && available.y >= image.height()
                                );
                                let original_ratio = pixels[0] as f32 / pixels[1] as f32;
                                assert!(
                                    (image.width() / image.height() - original_ratio).abs()
                                        < 1.0e-4
                                );
                                hit_box = Some(image);
                            },
                        );
                    });
                });
                assert_eq!(output.pixels_per_point, dpi);
                let hit_box = hit_box.unwrap();
                let triangles = context.tessellate(output.shapes, output.pixels_per_point);
                let drawn = triangles
                    .iter()
                    .find_map(|primitive| match &primitive.primitive {
                        egui::epaint::Primitive::Mesh(mesh) if mesh.texture_id == texture.id() => {
                            Some(mesh.calc_bounds())
                        }
                        _ => None,
                    });
                assert_eq!(drawn, Some(hit_box));
            }
        }
    }

    #[test]
    fn mock_review_zoom_uses_the_same_scale_for_both_axes() {
        let pixels = Vec2::new(1080.0, 1920.0);
        let viewport = Vec2::new(623.0, 363.0);
        let fit = display_size(pixels, viewport, 1.0).unwrap();
        let zoomed = display_size(pixels, viewport, 2.5).unwrap();
        assert!((zoomed - fit * 2.5).length() < 1.0e-3);
        assert!(display_size(pixels, Vec2::ZERO, 1.0).is_none());
    }
}
