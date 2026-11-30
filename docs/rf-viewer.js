(() => {
  const viewer = document.getElementById('rf-viewer');
  if (!viewer) return;
  const chart = document.getElementById('rf-chart');
  const select = document.getElementById('rf-frequency');
  const map = document.getElementById('rf-map');

  function svg(tag, attrs, parent = chart, text = '') {
    const node = document.createElementNS('http://www.w3.org/2000/svg', tag);
    for (const [k, v] of Object.entries(attrs)) node.setAttribute(k, v);
    node.textContent = text;
    parent.append(node);
    return node;
  }

  function setup(data) {
    const { samples, bounds, ports, trace } = data;
    const first = samples[0].mhz, last = samples[samples.length - 1].mhz;
    const left = 46, right = 483, top = 24, bottom = 185;
    const x = f => left + (right - left) * (f - first) / (last - first);
    const floor = 5 * Math.floor(Math.min(...samples.flatMap(s => [s.s11, s.s21])) / 5);
    const ceil = 5 * Math.ceil(Math.max(0, ...samples.flatMap(s => [s.s11, s.s21])) / 5);
    const y = db => bottom - (bottom - top) * (db - floor) / (ceil - floor);
    const peak = Math.max(...samples.map(s => Math.max(...s.ez)));
    const colors = Array.from({ length: 256 }, (_, i) => `hsl(${240 * (1 - i / 255)} 83% 48%)`);
    const format = n => n.toFixed(2).replace('-', '−') + ' dB';
    const ctx = map.getContext('2d');
    if (!ctx) throw new Error('Canvas unavailable');

    // Ez is sampled on a nonuniform Yee grid. Use the same midpoint cells
    // and sweep-wide linear scale as the editor's two-port overlay.
    const px = v => map.width * (v - bounds[0]) / (bounds[2] - bounds[0]);
    const py = v => map.height * (v - bounds[1]) / (bounds[3] - bounds[1]);
    const edges = (axis, scale) => [axis[0], ...axis.slice(1).map((v,i) => (v + axis[i]) / 2), axis[axis.length - 1]].map(v => Math.round(scale(v)));
    const xx = edges(data.x, px), yy = edges(data.y, py);
    function drawMap(sample) {
      ctx.fillStyle = '#131e35';
      ctx.fillRect(0, 0, map.width, map.height);
      for (let j = 0; j < data.y.length; j++) {
        for (let i = 0; i < data.x.length; i++) {
          ctx.fillStyle = colors[Math.round(255 * sample.ez[j * data.x.length + i] / peak)];
          ctx.fillRect(xx[i], yy[j], xx[i + 1] - xx[i], yy[j + 1] - yy[j]);
        }
      }
      ctx.beginPath();
      trace.forEach(([x,y],i) => { if (i === 0) ctx.moveTo(px(x),py(y)); else ctx.lineTo(px(x),py(y)); });
      ctx.closePath();
      ctx.strokeStyle = 'rgba(255,255,255,.7)';
      ctx.lineWidth = 2;
      ctx.stroke();
      ports.forEach(([x,y],i) => {
        ctx.beginPath();
        ctx.arc(px(x),py(y),6,0,Math.PI*2);
        ctx.fillStyle = '#fff';
        ctx.fill();
        ctx.strokeStyle = '#15234e';
        ctx.stroke();
        ctx.font = 'bold 28px system-ui';
        ctx.textAlign = i === 0 ? 'left' : 'right';
        ctx.lineWidth = 4;
        const label = `P${i + 1}`;
        ctx.strokeText(label,px(x),py(y)-15);
        ctx.fillText(label,px(x),py(y)-15);
        ctx.lineWidth = 2;
      });
      map.setAttribute('aria-label', `${sample.mhz} MHzの垂直電界分布。左が入力P1、右が出力P2。`);
    }

    svg('text', { x: 14, y: 16 }, chart, 'dB');
    for (let db = floor; db <= ceil; db += 5) {
      svg('line', {x1:left, x2:right, y1:y(db), y2:y(db), class:'rf-gridline'});
      svg('text', {x:left-9, y:y(db)+4, 'text-anchor':'end'}, chart, String(db));
    }
    for (const f of [500,1000,1500,2000]) {
      svg('text', {x:x(f), y:bottom+20, 'text-anchor':'middle'}, chart, String(f));
    }
    svg('text', {x:(left+right)/2, y:223, 'text-anchor':'middle'}, chart, '周波数 (MHz)');
    const cursor = svg('line', {y1:top, y2:bottom, class:'rf-cursor'});
    const markers = {};
    for (const key of ['s11','s21']) {
      const series = svg('g', {class:'rf-line-'+key});
      svg('polyline', {points:samples.map(s => [x(s.mhz), y(s[key])].join(',')).join(' '), fill:'none'}, series);
      for (const sample of samples) svg('circle', {cx:x(sample.mhz), cy:y(sample[key]), r:2.6}, series);
      markers[key] = svg('circle', {r:5.5, class:'rf-marker'}, series);
    }
    for (const s of samples) select.add(new Option(s.mhz + ' MHz', String(s.mhz)));
    chart.setAttribute('aria-valuemin', first);
    chart.setAttribute('aria-valuemax', last);
    document.getElementById('rf-max').textContent = peak.toFixed(1) + ' V/m RMS';
    document.getElementById('rf-depth').textContent = `表面から ${data.depth_mm.toFixed(2)} mm`;

    let current = 0;
    function choose(i) {
      current = Math.max(0, Math.min(i, samples.length-1));
      const s = samples[current], cx = x(s.mhz);
      select.selectedIndex = current;
      chart.setAttribute('aria-valuenow', s.mhz);
      chart.setAttribute('aria-valuetext', s.mhz + ' MHz');
      cursor.setAttribute('x1', cx);
      cursor.setAttribute('x2', cx);
      for (const key of ['s11','s21']) {
        markers[key].setAttribute('cx', cx);
        markers[key].setAttribute('cy', y(s[key]));
        document.getElementById('rf-'+key).textContent = format(s[key]);
      }
      drawMap(s);
      document.getElementById('rf-reading').textContent = `${s.mhz} MHz、S21 ${format(s.s21)}、S11 ${format(s.s11)}`;
    }
    select.addEventListener('change', () => choose(select.selectedIndex));
    chart.addEventListener('click', event => {
      const point = new DOMPoint(event.clientX,event.clientY).matrixTransform(chart.getScreenCTM().inverse());
      choose(samples.reduce((best,s,i) => Math.abs(point.x-x(s.mhz)) < Math.abs(point.x-x(samples[best].mhz)) ? i : best, 0));
    });
    chart.addEventListener('keydown', event => {
      const keys = {ArrowRight:current+1, ArrowUp:current+1, ArrowLeft:current-1, ArrowDown:current-1, Home:0, End:samples.length-1};
      if (!Object.hasOwn(keys, event.key)) return;
      event.preventDefault();
      choose(keys[event.key]);
    });
    choose(0);
    viewer.hidden = false;
  }

  fetch(viewer.dataset.results).then(response => {
    if (!response.ok) throw new Error('Field data unavailable');
    return response.json();
  }).then(setup).catch(() => { document.getElementById('rf-load-error').hidden = false; });
})();
