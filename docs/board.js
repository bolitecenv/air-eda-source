// Original two-layer illustration for the public edition.
const canvas = document.querySelector('#board');
const ctx = canvas.getContext('2d');
const buttons = [...document.querySelectorAll('[data-side]')];

function box(x, y, w, h, radius, fill) {
  ctx.fillStyle = fill;
  ctx.beginPath();
  ctx.roundRect(x, y, w, h, radius);
  ctx.fill();
}
function line(points, color, width) {
  ctx.beginPath();
  points.forEach(([x, y], i) => i ? ctx.lineTo(x, y) : ctx.moveTo(x, y));
  ctx.strokeStyle = color;
  ctx.lineWidth = width;
  ctx.lineJoin = 'round';
  ctx.lineCap = 'round';
  ctx.stroke();
}
function disc(x, y, radius, fill) {
  ctx.beginPath();
  ctx.arc(x, y, radius, 0, 2 * Math.PI);
  ctx.fillStyle = fill;
  ctx.fill();
}
function silk(text, x, y, size = 12) {
  ctx.fillStyle = '#f9f0d0';
  ctx.font = '600 ' + size + 'px ui-monospace, monospace';
  ctx.fillText(text, x, y);
}
function draw(side) {
  const front = side === 'front';
  const gold = '#d7ad66';
  const trace = front ? '#60a994' : '#819cc3';
  ctx.clearRect(0, 0, canvas.width, canvas.height);
  ctx.save();
  ctx.translate(480, 353);
  ctx.rotate(-0.17);
  ctx.scale(1.31, 1.24);
  ctx.translate(-300, -190);
  ctx.shadowBlur = 23;
  ctx.shadowOffsetY = 15;
  ctx.shadowColor = '#11266499';
  box(0, 8, 600, 380, 22, '#b39462');
  ctx.shadowColor = 'transparent';
  box(0, 0, 600, 380, 22, front ? '#24675d' : '#445b84');
  ctx.strokeStyle = front ? '#99c5ae' : '#adbed5';
  ctx.lineWidth = 1;
  ctx.beginPath();
  ctx.roundRect(8, 8, 584, 364, 16);
  ctx.stroke();
  for (const x of [26, 574]) for (const y of [26, 354]) {
    disc(x, y, 11, gold);
    disc(x, y, 6, '#243d93');
  }
  for (let i = 0; i < 10; i++) {
    const y = 86 + i * 22;
    for (const dir of [-1, 1]) {
      ctx.save();
      ctx.translate(300, 0);
      ctx.scale(dir, 1);
      const pin = 148 + i * 8;
      const turn = front ? 115 : 145;
      line([[53, pin], [turn, pin], [turn + Math.abs(y - pin), y], [224, y]], trace, 3.5);
      disc(turn, pin, 3, gold);
      disc(turn, pin, 1.45, '#1f4c52');
      box(218, y - 5, 21, 10, 2, gold);
      if (front) box(228, y - 3, 7, 6, 1, '#d5d7be');
      ctx.restore();
    }
  }
  for (const x of [52, 538]) {
    box(x, 70, 12, 239, 3, front ? '#253833' : '#7387a4');
    for (let i = 0; i < 10; i++) {
      disc(x + 6, 86 + i * 22, 5, gold);
      disc(x + 6, 86 + i * 22, 2.5, '#222e3d');
    }
  }
  for (let i = 0; i < 12; i++) {
    for (const sign of [-1, 1]) {
      const x = 256 + i * 8;
      const end = x + sign * (22 + i * 2);
      const y = sign === -1 ? 119 - i * 2 : 260 + i * 2;
      line([[x, 190 + sign * 44], [x, y], [end, y + sign * Math.abs(x - end)]], trace, 2.8);
      disc(end, y + sign * Math.abs(x - end), 3.3, gold);
      disc(end, y + sign * Math.abs(x - end), 1.65, '#26484f');
    }
  }
  if (front) {
    for (let i = 0; i < 12; i++) for (const delta of [0, 104]) {
      box(247 + delta, 146 + i * 8, 7, 4, 1, '#d3cbaf');
      box(255 + i * 8, 138 + delta, 4, 8, 1, '#d3cbaf');
    }
    box(253, 144, 99, 99, 5, '#202e35');
    box(257, 148, 91, 91, 4, '#37454a');
    disc(267, 158, 3, '#a0aca8');
    silk('AIR-eda', 270, 199, 15);
    for (const y of [56, 308]) for (let i = 0; i < 4; i++) {
      const x = 375 + i * 19;
      box(x, y, 10, 22, 2, '#c8be9a');
      box(x, y + 5, 10, 12, 1, '#514a42');
    }
    silk('U1', 357, 143);
    silk('J1', 48, 63);
    silk('J2', 537, 63);
  } else {
    for (let i = 0; i < 6; i++) for (let j = 0; j < 6; j++) {
      disc(278 + i * 9, 168 + j * 9, 3, gold);
      disc(278 + i * 9, 168 + j * 9, 1.3, '#394765');
    }
  }
  silk('AIR-eda', 80, 53, 27);
  silk(front ? 'Top copper' : 'Bottom copper', 80, 335);
  silk('Rev. A', 474, 353);
  ctx.restore();
}
for (const button of buttons) {
  button.addEventListener('click', () => {
    for (const item of buttons) item.setAttribute('aria-pressed', String(item === button));
    draw(button.dataset.side);
  });
}
draw('front');
