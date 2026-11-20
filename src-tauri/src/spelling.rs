//! Spelling results only. WebKit must not own spelling markers or correction UI.
use serde::Serialize;

const MAX_TEXT_UNITS: usize = 16_384;

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct SpellingRange {
    pub from: usize,
    pub to: usize,
}

fn text_length(text: &str) -> Result<usize, String> {
    let length = text.encode_utf16().count();
    if length > MAX_TEXT_UNITS {
        return Err("Spelling check exceeds the text limit.".into());
    }
    Ok(length)
}

#[cfg(target_os = "macos")]
#[tauri::command]
pub async fn spell_check(
    app: tauri::AppHandle,
    text: String,
) -> Result<Vec<SpellingRange>, String> {
    if text_length(&text)? == 0 {
        return Ok(Vec::new());
    }
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let cleanup_app = app.clone();
    tokio::time::timeout(std::time::Duration::from_secs(15), async {
        // The request, not the callback, owns the native document. Drop also
        // closes it after failure, timeout, or cancellation of this future.
        let _document =
            macos::on_main_thread(&app, move || macos::start_check(cleanup_app, text, sender))
                .await?;
        receiver
            .await
            .map_err(|_| "Spelling check ended before returning results.".to_string())?
    })
    .await
    .map_err(|_| "Spelling check timed out.".to_string())?
}

#[cfg(target_os = "macos")]
#[tauri::command]
pub async fn spell_suggest(app: tauri::AppHandle, word: String) -> Result<Vec<String>, String> {
    if word.is_empty() || word.encode_utf16().count() > 256 {
        return Ok(Vec::new());
    }
    macos::on_main_thread(&app, move || macos::suggest(&word)).await
}

#[cfg(target_os = "macos")]
mod macos {
    use super::SpellingRange;
    use block2::RcBlock;
    use objc2::{rc::Retained, AnyThread};
    use objc2_app_kit::NSSpellChecker;
    use objc2_foundation::{
        NSArray, NSOrthography, NSRange, NSString, NSTextCheckingResult, NSTextCheckingType,
    };
    use std::{
        panic::{AssertUnwindSafe, UnwindSafe},
        ptr::NonNull,
        sync::Mutex,
    };
    use tokio::sync::oneshot;

    fn protect<T>(operation: impl FnOnce() -> T + UnwindSafe) -> Result<T, String> {
        // Rust catch_unwind cannot catch Objective-C exceptions. Catch them at
        // each native entry, including the later callback and document cleanup.
        objc2::exception::catch(operation)
            .map_err(|_| "The macOS spelling service raised an exception.".to_string())
    }

    fn native_text(text: &str) -> Retained<NSString> {
        let mut units: Vec<u16> = text.encode_utf16().collect();
        // NSString::from_str decodes UTF-8 bytes and consumes a leading BOM.
        // Copy characters instead, preserving every JavaScript UTF-16 offset.
        // SAFETY: the buffer is valid for its length, including length zero;
        // initWithCharacters copies it and does not retain or modify the pointer.
        unsafe {
            NSString::initWithCharacters_length(
                NSString::alloc(),
                NonNull::new(units.as_mut_ptr()).unwrap(),
                units.len(),
            )
        }
    }

    pub(super) async fn on_main_thread<T: Send + 'static>(
        app: &tauri::AppHandle,
        operation: impl FnOnce() -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        let (sender, receiver) = oneshot::channel();
        app.run_on_main_thread(move || {
            // A cancelled receiver drops the result here, including any native
            // document guard created while this main-thread task was queued.
            let _ = sender.send(operation());
        })
        .map_err(|error| error.to_string())?;
        receiver
            .await
            .map_err(|_| "The macOS spelling task ended before returning results.".to_string())?
    }

    pub(super) struct SpellDocument {
        app: tauri::AppHandle,
        tag: isize,
    }

    impl Drop for SpellDocument {
        fn drop(&mut self) {
            let tag = self.tag;
            if let Err(error) = self.app.run_on_main_thread(move || {
                if let Err(error) = protect(|| {
                    NSSpellChecker::sharedSpellChecker().closeSpellDocumentWithTag(tag);
                }) {
                    log::warn!("Could not close spelling document: {error}");
                }
            }) {
                log::warn!("Could not schedule spelling document cleanup: {error}");
            }
        }
    }

    pub(super) fn start_check(
        app: tauri::AppHandle,
        text: String,
        sender: oneshot::Sender<Result<Vec<SpellingRange>, String>>,
    ) -> Result<SpellDocument, String> {
        let document = SpellDocument {
            app,
            tag: protect(NSSpellChecker::uniqueSpellDocumentTag)?,
        };
        let tag = document.tag;
        let sender = Mutex::new(Some(sender));
        protect(move || {
            let checker = NSSpellChecker::sharedSpellChecker();
            checker.setAutomaticallyIdentifiesLanguages(true);
            let text = native_text(&text);
            let length = text.length();
            let callback = RcBlock::new(
                move |_: isize,
                      results: NonNull<NSArray<NSTextCheckingResult>>,
                      _: NonNull<NSOrthography>,
                      _: isize| {
                    // Only read AppKit's results. An exception discards the
                    // local ranges; no partially changed state is reused.
                    let ranges = protect(AssertUnwindSafe(|| {
                        // SAFETY: AppKit owns these results during the callback.
                        let results = unsafe { results.as_ref() };
                        let mut ranges = Vec::new();
                        for result in results {
                            let range = result.range();
                            if result.resultType() == NSTextCheckingType::Spelling
                                && range.length > 0
                                && range.location < length
                                && range.length <= length - range.location
                            {
                                ranges.push(SpellingRange {
                                    from: range.location,
                                    to: range.location + range.length,
                                });
                            }
                        }
                        ranges
                    }));
                    if let Some(sender) = sender.lock().ok().and_then(|mut slot| slot.take()) {
                        let _ = sender.send(ranges);
                    }
                },
            );
            // No correction/replacement types, options, or UI calls. AppKit
            // copies the string and block. Derive the range from that string.
            unsafe {
                checker.requestCheckingOfString_range_types_options_inSpellDocumentWithTag_completionHandler(
                    &text, NSRange::new(0, length),
                    (NSTextCheckingType::Spelling | NSTextCheckingType::Orthography).bits(),
                    None, tag, Some(&callback),
                );
            }
        })?;
        Ok(document)
    }

    pub(super) fn suggest(word: &str) -> Result<Vec<String>, String> {
        protect(|| {
            let checker = NSSpellChecker::sharedSpellChecker();
            let word = native_text(word);
            if checker.checkSpellingOfString_startingAt(&word, 0).length == 0 {
                return Vec::new();
            }
            let range = NSRange::new(0, word.length());
            checker
                .guessesForWordRange_inString_language_inSpellDocumentWithTag(range, &word, None, 0)
                .map(|guesses| guesses.iter().map(|guess| guess.to_string()).collect())
                .unwrap_or_default()
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn native_text_preserves_utf16_code_units_and_full_ranges() {
            for text in [
                "",
                "\u{feff}",
                "\u{feff}Nov 19, 2026\r\nTranscript",
                "\u{feff}\u{feff}😀 mispelled",
                "hello\u{feff}world",
                "😀 Straße cafe\u{301}\r\nnext\0line",
            ] {
                let expected: Vec<u16> = text.encode_utf16().collect();
                let native = protect(|| native_text(text)).unwrap();
                assert_eq!(native.length(), expected.len(), "{text:?}");
                let actual: Vec<u16> = (0..native.length())
                    .map(|index| native.characterAtIndex(index))
                    .collect();
                assert_eq!(actual, expected, "{text:?}");
                // This is the Foundation call that threw inside NSSpellChecker.
                assert!(
                    protect(|| native.paragraphRangeForRange(NSRange::new(0, expected.len())))
                        .is_ok()
                );
            }
        }

        #[test]
        fn objective_c_range_exceptions_return_errors_instead_of_aborting() {
            let text = native_text("hello");
            let result = protect(|| text.substringWithRange(NSRange::new(0, text.length() + 1)));
            assert_eq!(
                result.unwrap_err(),
                "The macOS spelling service raised an exception."
            );
            // A failure must not make later native calls fail.
            assert_eq!(
                protect(|| text.substringWithRange(NSRange::new(0, 5)))
                    .unwrap()
                    .to_string(),
                "hello"
            );
        }
    }
}

#[cfg(not(target_os = "macos"))]
#[tauri::command]
pub async fn spell_check(text: String) -> Result<Vec<SpellingRange>, String> {
    text_length(&text)?;
    Ok(Vec::new())
}

#[cfg(not(target_os = "macos"))]
#[tauri::command]
pub async fn spell_suggest(_word: String) -> Result<Vec<String>, String> {
    Ok(Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_limit_counts_utf16_units() {
        assert_eq!(text_length("😀 Straße"), Ok(9));
        assert!(text_length(&"a".repeat(MAX_TEXT_UNITS)).is_ok());
        assert!(text_length(&"😀".repeat(MAX_TEXT_UNITS / 2 + 1)).is_err());
    }

    #[test]
    fn renderer_ranges_keep_utf16_offsets() {
        assert_eq!(
            serde_json::to_value(SpellingRange { from: 3, to: 8 }).unwrap(),
            serde_json::json!({ "from": 3, "to": 8 })
        );
    }
}
