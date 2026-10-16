let count = 0
document.querySelector('#counter').onclick = event => { event.target.textContent = `Count: ${++count}` }
document.querySelector('#data').textContent = (await (await fetch('page.json')).json()).message
try { window.parent.document.body; document.body.dataset.isolated = 'false' }
catch { document.body.dataset.isolated = 'true' }
