use product_os_utilities::ProductOSError;

/// Vertically stitch PNG slices (same width assumed; uses `image` crate).
#[allow(dead_code)]
pub fn stitch_vertical_pngs(slices: &[Vec<u8>]) -> Result<Vec<u8>, ProductOSError> {
    if slices.is_empty() {
        return Err(ProductOSError::GenericError(
            "no screenshot slices to stitch".into(),
        ));
    }
    if slices.len() == 1 {
        return Ok(slices[0].clone());
    }

    let mut decoded: Vec<image::RgbaImage> = Vec::with_capacity(slices.len());
    let mut total_height: u32 = 0;
    let mut width: u32 = 0;

    for slice in slices {
        let img = image::load_from_memory(slice)
            .map_err(|e| ProductOSError::GenericError(format!("decode png slice: {e}")))?
            .to_rgba8();
        if width == 0 {
            width = img.width();
        } else if img.width() != width {
            return Err(ProductOSError::GenericError(
                "screenshot stitch width mismatch".into(),
            ));
        }
        total_height = total_height.saturating_add(img.height());
        decoded.push(img);
    }

    let mut canvas = image::RgbaImage::new(width, total_height);
    let mut offset_y: u32 = 0;
    for img in decoded {
        image::imageops::overlay(&mut canvas, &img, 0, i64::from(offset_y));
        offset_y = offset_y.saturating_add(img.height());
    }

    let mut out = Vec::new();
    let mut cursor = std::io::Cursor::new(&mut out);
    canvas
        .write_to(&mut cursor, image::ImageFormat::Png)
        .map_err(|e| ProductOSError::GenericError(format!("encode stitched png: {e}")))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiny_png() -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([10, 20, 30, 255]));
        let mut buf = Vec::new();
        let mut c = std::io::Cursor::new(&mut buf);
        img.write_to(&mut c, image::ImageFormat::Png).unwrap();
        buf
    }

    #[test]
    fn stitch_single_returns_same_bytes() {
        let png = tiny_png();
        let out = stitch_vertical_pngs(&[png.clone()]).unwrap();
        assert_eq!(out, png);
    }

    #[test]
    fn stitch_two_increases_height() {
        let a = tiny_png();
        let b = tiny_png();
        let out = stitch_vertical_pngs(&[a, b]).unwrap();
        let img = image::load_from_memory(&out).unwrap();
        assert_eq!(img.height(), 4);
        assert_eq!(img.width(), 2);
    }
}
