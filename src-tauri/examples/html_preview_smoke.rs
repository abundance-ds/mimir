#[path = "../src/html_preview.rs"]
mod html_preview;

#[tauri::command]
fn smoke_result(app: tauri::AppHandle, result: serde_json::Value) {
    println!("HTML_PREVIEW_NATIVE: {result}");
    let ok = result.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
    app.exit(if ok { 0 } else { 1 });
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
    let html = format!(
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
    tauri::Builder::default()
        .register_uri_scheme_protocol("html-preview", |_context, request| {
            html_preview::serve(request)
        })
        .register_uri_scheme_protocol("smoke", move |_context, _request| {
            tauri::http::Response::builder()
                .header("Content-Type", "text/html")
                .body(html.as_bytes().to_vec())
                .unwrap()
        })
        .invoke_handler(tauri::generate_handler![
            html_preview::html_preview_open,
            html_preview::html_preview_close,
            smoke_result
        ])
        .setup(|app| {
            tauri::WebviewWindowBuilder::new(
                app,
                "main",
                tauri::WebviewUrl::CustomProtocol("smoke://localhost/".parse().unwrap()),
            )
            .title("Mimir HTML preview verification")
            .visible(false)
            .build()?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if matches!(event, tauri::WindowEvent::Destroyed) {
                html_preview::close_window(window.label());
            }
        })
        .run(tauri::generate_context!())
        .expect("native HTML preview smoke");
    assert_eq!(std::fs::read_to_string(&source).unwrap(), "saved source");
}
