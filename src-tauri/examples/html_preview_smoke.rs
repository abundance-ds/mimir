#[path = "../src/html_preview.rs"]
mod html_preview;

static SMOKE_OK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[tauri::command]
fn smoke_result(app: tauri::AppHandle, result: serde_json::Value) {
    println!("HTML_PREVIEW_NATIVE: {result}");
    let ok = result.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
    SMOKE_OK.store(ok, std::sync::atomic::Ordering::Relaxed);
    app.exit(if ok { 0 } else { 1 });
}

// Exercise the installed NSMenu accelerator without global key injection or
// Accessibility permission. The action still travels through Tauri's menu IPC.
#[tauri::command]
async fn smoke_tab_key(window: tauri::WebviewWindow, direction: i32) -> Result<bool, String> {
    #[cfg(target_os = "macos")]
    {
        use objc2::MainThreadMarker;
        use objc2_app_kit::{NSApplication, NSEvent, NSEventModifierFlags, NSEventType};
        use objc2_foundation::{NSPoint, NSString};
        let (send, receive) = tokio::sync::oneshot::channel();
        window.run_on_main_thread(move || {
            let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
            let keys = NSString::from_str(if direction < 0 { "\u{f702}" } else { "\u{f703}" });
            let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                NSEventType::KeyDown, NSPoint::ZERO,
                NSEventModifierFlags::Command | NSEventModifierFlags::Option,
                0.0, 0, None, &keys, &keys, false, if direction < 0 { 123 } else { 124 },
            ).unwrap();
            let matched = app.mainMenu().is_some_and(|menu| menu.performKeyEquivalent(&event));
            let _ = send.send(matched);
        }).map_err(|error| error.to_string())?;
        receive.await.map_err(|error| error.to_string())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (window, direction);
        Err("The native keyboard probe requires macOS.".into())
    }
}

fn main() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("index.html");
    std::fs::write(&source, "saved source").unwrap();
    std::fs::write(dir.path().join("style.css"), "body{color:rgb(32,60,70)}").unwrap();
    std::fs::write(dir.path().join("data.json"), "{\"ok\":true}").unwrap();
    std::fs::write(dir.path().join("page.js"), r#"
      let isolated=false; try {parent.document.body} catch {isolated=true}
      fetch('data.json').then(r=>r.json()).then(data=>parent.postMessage({nativeSmoke:true, ok:data.ok && isolated && !window.__TAURI_INTERNALS__ && getComputedStyle(document.body).color==='rgb(32, 60, 70)', title:document.querySelector('h1').textContent},'*')).catch(e=>parent.postMessage({nativeSmoke:true,ok:false,error:String(e)},'*'));
    "#).unwrap();
    let path = serde_json::to_string(source.to_str().unwrap()).unwrap();
    let mut html = format!(
        r#"<!doctype html><html><body><script>
      const invoke=(c,a)=>window.__TAURI_INTERNALS__.invoke(c,a);
      const path={path};
      let locationId;
      const content='<html><head><link rel="stylesheet" href="style.css"></head><body><h1>Unsaved text</h1><script type="module" src="page.js"><'+'/script></body></html>';
      addEventListener('message', async e=>{{ if(!e.data.nativeSmoke)return; await invoke('html_preview_close',{{id:locationId}}); await invoke('smoke_result',{{result:{{...e.data,ok:e.data.ok && e.data.title==='Unsaved text'}}}}); }});
      invoke('html_preview_open',{{path,content,workspacePath:null}}).then(result=>{{locationId=result.id;const frame=document.createElement('iframe');frame.sandbox='allow-scripts allow-forms allow-modals allow-downloads';frame.src=result.url;document.body.append(frame)}}).catch(e=>invoke('smoke_result',{{result:{{ok:false,error:String(e)}}}}));
      setTimeout(()=>invoke('smoke_result',{{result:{{ok:false,error:'timeout'}}}}),15000);
    </script></body></html>"#
    );
    let keyboard_script = std::env::var("MIMIR_HTML_PREVIEW_KEYBOARD_SCRIPT")
        .ok()
        .map(|path| std::fs::read(path).expect("read bundled keyboard probe"));
    let keyboard_probe = keyboard_script.is_some();
    if keyboard_script.is_some() {
        html = format!(
            r#"<!doctype html><html><body><script>window.__HTML_SMOKE_SOURCE__={path}</script><script type="module" src="keyboard.js"></script></body></html>"#
        );
    }
    let exit_code = tauri::Builder::default()
        .register_uri_scheme_protocol("html-preview", |_context, request| {
            html_preview::serve(request)
        })
        .register_uri_scheme_protocol("smoke", move |_context, request| {
            if request.uri().path() == "/keyboard.js" {
                return tauri::http::Response::builder()
                    .header("Content-Type", "text/javascript")
                    .body(keyboard_script.clone().unwrap_or_default())
                    .unwrap();
            }
            tauri::http::Response::builder()
                .header("Content-Type", "text/html")
                .body(html.as_bytes().to_vec())
                .unwrap()
        })
        .invoke_handler(tauri::generate_handler![
            html_preview::html_preview_open,
            html_preview::html_preview_close,
            smoke_result,
            smoke_tab_key
        ])
        .setup(move |app| {
            tauri::WebviewWindowBuilder::new(
                app,
                "main",
                tauri::WebviewUrl::CustomProtocol("smoke://localhost/".parse().unwrap()),
            )
            .title("Mimir HTML preview verification")
            .visible(keyboard_probe)
            .build()?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if matches!(event, tauri::WindowEvent::Destroyed) {
                html_preview::close_window(window.label());
            }
        })
        .build(tauri::generate_context!())
        .expect("native HTML preview smoke")
        .run_return(|_, _| {});
    assert_eq!(std::fs::read_to_string(&source).unwrap(), "saved source");
    assert_eq!(exit_code, 0, "native HTML preview smoke failed");
    assert!(
        SMOKE_OK.load(std::sync::atomic::Ordering::Relaxed),
        "native HTML preview smoke failed"
    );
}
