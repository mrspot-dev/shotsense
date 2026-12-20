//! Local text extraction.
//!
//! Runs entirely on the machine through the OCR engine Windows already ships,
//! so it costs nothing, works offline and never sends the capture anywhere.
//! The Claude-backed "Image to Text" template stays as the fallback for
//! handwriting, odd layouts and languages the user has no language pack for.

use base64::Engine;

#[tauri::command]
pub async fn extract_text(screenshot_base64: String) -> Result<String, String> {
    let png = base64::engine::general_purpose::STANDARD
        .decode(&screenshot_base64)
        .map_err(|e| format!("Invalid base64: {}", e))?;

    // The WinRT calls below block on IAsyncOperation, so keep them off the
    // async runtime's worker threads.
    tokio::task::spawn_blocking(move || imp::recognize(&png))
        .await
        .map_err(|e| format!("Task join error: {}", e))?
}

#[cfg(windows)]
mod imp {
    use windows::Graphics::Imaging::BitmapDecoder;
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream};

    fn err(context: &str, e: windows::core::Error) -> String {
        format!("{}: {}", context, e.message())
    }

    pub fn recognize(png: &[u8]) -> Result<String, String> {
        let stream = InMemoryRandomAccessStream::new().map_err(|e| err("OCR stream", e))?;

        let writer = DataWriter::CreateDataWriter(&stream).map_err(|e| err("OCR writer", e))?;
        writer.WriteBytes(png).map_err(|e| err("OCR write", e))?;
        writer
            .StoreAsync()
            .and_then(|op| op.get())
            .map_err(|e| err("OCR store", e))?;
        writer
            .FlushAsync()
            .and_then(|op| op.get())
            .map_err(|e| err("OCR flush", e))?;
        // Detach so dropping the writer does not close the stream underneath us.
        let _ = writer.DetachStream();
        stream.Seek(0).map_err(|e| err("OCR seek", e))?;

        let decoder = BitmapDecoder::CreateAsync(&stream)
            .and_then(|op| op.get())
            .map_err(|e| err("OCR decode", e))?;
        let bitmap = decoder
            .GetSoftwareBitmapAsync()
            .and_then(|op| op.get())
            .map_err(|e| err("OCR bitmap", e))?;

        // Follows the languages installed in Windows. Without a matching
        // language pack this fails outright rather than returning gibberish.
        let engine = OcrEngine::TryCreateFromUserProfileLanguages().map_err(|e| {
            format!(
                "No OCR language available: {}. Add a language pack in Windows settings.",
                e.message()
            )
        })?;

        let result = engine
            .RecognizeAsync(&bitmap)
            .and_then(|op| op.get())
            .map_err(|e| err("OCR run", e))?;

        // Text() flattens everything into a single line, which destroys code,
        // tables and anything else where layout carries meaning. Walk the lines
        // instead and keep the breaks.
        let lines = result.Lines().map_err(|e| err("OCR lines", e))?;
        let count = lines.Size().map_err(|e| err("OCR line count", e))?;

        let mut out = String::new();
        for i in 0..count {
            let line = lines.GetAt(i).map_err(|e| err("OCR line", e))?;
            let text = line.Text().map_err(|e| err("OCR line text", e))?;
            out.push_str(&text.to_string());
            out.push('\n');
        }

        Ok(out.trim_end().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blank_png() -> Vec<u8> {
        use screenshots::image::{ImageBuffer, ImageFormat, Rgba};
        let img: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_pixel(64, 64, Rgba([255, 255, 255, 255]));
        let mut out = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut out), ImageFormat::Png)
            .expect("encode blank png");
        out
    }

    /// Drives the whole chain: stream, decoder, bitmap, engine. A blank image
    /// has nothing to read, so the assertion is on the pipeline holding up.
    /// On a machine without any OCR language pack the engine legitimately
    /// refuses, and that message is a defined outcome rather than a defect.
    /// Windows only: elsewhere `recognize` is a stub with its own message.
    #[cfg(windows)]
    #[test]
    fn the_pipeline_runs_end_to_end_on_a_valid_image() {
        match imp::recognize(&blank_png()) {
            Ok(text) => assert!(
                text.trim().is_empty(),
                "blank image produced text: {:?}",
                text
            ),
            Err(e) => assert!(
                e.contains("No OCR language available"),
                "unexpected OCR failure: {}",
                e
            ),
        }
    }

    #[test]
    fn malformed_image_data_is_rejected() {
        let err = imp::recognize(b"this is not a png").expect_err("garbage must not decode");
        assert!(!err.is_empty());
    }

    /// Diagnostic, not part of the suite. Point it at a real screenshot to see
    /// what the engine actually reads:
    ///   OCR_TEST_IMAGE=C:/path/shot.png cargo test --lib ocr_reads -- --ignored --nocapture
    #[test]
    #[ignore]
    fn ocr_reads_a_supplied_image() {
        let path = std::env::var("OCR_TEST_IMAGE").expect("set OCR_TEST_IMAGE");
        let bytes = std::fs::read(&path).expect("read image");
        println!("--- recognized from {} ---", path);
        println!("{}", imp::recognize(&bytes).expect("recognize"));
    }
}

#[cfg(not(windows))]
mod imp {
    /// macOS would use the Vision framework here. Until that exists the command
    /// fails loudly rather than returning an empty string that reads like a
    /// picture without any text in it.
    pub fn recognize(_png: &[u8]) -> Result<String, String> {
        Err("Local text extraction is only available on Windows".to_string())
    }
}
