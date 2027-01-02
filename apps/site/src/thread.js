// 실: 명주실 수백 올이 흩어져 있다가 한 줄기로 모인다. 한 올마다 3차원 위치와 결 방향을 셈해 빛을 받는다(Kajiya-Kay).
// 한 가닥으로 시작해 에이전트 카드를 지날 때마다 그 색의 가닥이 더해진다. 스크롤만큼 풀려 나온다.
function silk(canvas, pg, waypoints, still) {
  const gl = canvas.getContext('webgl2', { antialias: true, alpha: true, premultipliedAlpha: true }); if (!gl) return;
  const STEP = 8, N = 600, PAD = 220;
  const common = `#version 300 es
precision highp float; precision highp int;
uniform highp sampler2D path; uniform int count, first; uniform float time, tip, k; uniform vec2 view, joins; uniform float top; uniform vec3 cut; uniform vec2 born;
float h(float n){ return fract(sin(n*127.1+11.7)*43758.5453); }`;
  // cut = 베틀 가로대의 높이, 가운데, 기울기. 실은 가로대 선에서 끝난다
  const fade = `
float fade(vec2 p){ float y = cut.x + cut.z*(p.x-cut.y); return 1.-smoothstep(y-6., y+5., p.y); }`;
  const body = `
// 세 갈래로 갈라질 때 갈래마다 옆으로 비키는 거리
float off(int i, int g){ vec2 e = texelFetch(path, ivec2(clamp(i, 0, count-1),2), 0).xy; return g==0 ? -e.x : g==2 ? e.y : 0.; }
vec3 at(int i, float f, int g){
  i = clamp(i, 0, count-1); vec4 p = texelFetch(path, ivec2(i,0), 0); vec4 st = texelFetch(path, ivec2(i,1), 0); float open = st.x;
  float s = float(i)*${STEP}.0, a = h(f), b = h(f+.31), c = h(f+.73), t = time;
  float loose = exp(-max(0., tip-s)/110.); open += loose*46.*k;
  float plies = smoothstep(joins.x-12., joins.x+12., float(i));
  float A = (s+85.*sin(s/290.)+30.*sin(s/127.))/(80.*k) - t*.35 + float(g)*2.0944, B = A*1.9 + a*6.283, r = sqrt(b);
  vec2 o = vec2(sin(A),cos(A))*9.*k*plies + vec2(sin(B),cos(B))*8.*k*r;
  float side = (a+b+c-1.5)*1.35;
  float wave = sin(s/(150.+190.*b)+c*6.283+t*(.25+.3*a))*.5 + sin(s/(61.+70.*c)+a*6.283-t*.4)*.16;
  o.x += open*(side + wave*.55); o.y += open*.5*cos(s/210.+b*6.283+t*.2);
  if (c > .91) { o.x += k*20.*sin(s/(90.+80.*a)+b*6.283+t*.5); o.y += k*14.*cos(s/110.+a*6.283); }
  float u = a+b+c, rank = u<1. ? u*u*u/6. : u<2. ? (-2.*u*u*u+9.*u*u-9.*u+3.)/6. : 1.-pow(3.-u,3.)/6.; // 다발 안의 순서 그대로 펼쳐 서로 엇갈리지 않는다
  o = mix(o, vec2((rank-.5)*st.x*2.2 + sin(s/90.+t*.8+a*6.283)*.6, (h(f+.47)-.5)*16.), st.z);
  // 갈래는 저마다의 길과 그 직각을 쓴다
  vec4 sp = texelFetch(path, ivec2(i,2), 0); o.x += k*11.*sin(s/(170.+45.*float(g))+float(g)*2.4+t*.12)*smoothstep(0.,120.,sp.x);
  if (sp.x+sp.y > .5) { vec2 T = vec2(p.w,-p.z)*48. + vec2(off(i+3,g)-off(i-3,g), 0.); p.zw = normalize(vec2(-T.y, T.x)); }
  return vec3(p.xy + p.zw*o.x + vec2(off(i,g), 0.), o.y);
}`;
  const thread = [common + body + `
out vec4 color; out vec2 pos;
void main(){
  int f = gl_InstanceID, i = first + gl_VertexID/2, g = f%3; float id = float(f), a = h(id+.17), b = h(id+.57), s = float(i)*${STEP}.0;
  vec3 p = at(i,id,g), q = at(i+1,id,g), T = normalize(q-p+vec3(0,.0001,0)); vec2 n = normalize(vec2(-T.y,T.x)+1e-5);
  vec2 way = texelFetch(path, ivec2(min(i,count-1),1), 0).xy; float open = way.x;
  float w = mix(.75,1.55,b*b)*(1.-.3*smoothstep(60.,300.,open));
  p.xy += n*w*.5*(gl_VertexID%2==0 ? -1. : 1.);
  vec3 L = normalize(vec3(-.45,-.6,.66)), V = vec3(0,0,1), H = normalize(L+V);
  float tl = dot(T,L), th = dot(T,H), dif = sqrt(max(0.,1.-tl*tl)), sp = pow(sqrt(max(0.,1.-th*th)),70.);
  float depth = smoothstep(-19.,17.,p.z/k);
  vec3 c = g==0 ? vec3(.90,.45,.27) : g==1 ? vec3(.27,.47,.98) : vec3(.55,.36,.95);
  c = mix(c, vec3(.98,.80,.52), a<.2 ? .8 : .1*a);
  c = mix(c, mix(vec3(.62,.36,.13), vec3(1.,.80,.46), h(id+.77)), texelFetch(path, ivec2(min(i,count-1),2), 0).z);
  vec3 col = c*(.10+.78*dif*dif)*mix(.16,1.,depth) + mix(c,vec3(1.,.93,.80),.72)*sp*.95*mix(.12,1.,depth);
  float warp = texelFetch(path, ivec2(min(i,count-1),1), 0).z; col = mix(col, mix(col, mix(c, vec3(.93,.66,.34), .5)*(.22+.8*h(id+.23)*h(id+.23)) + vec3(.02), .45), warp);
  float run = fract((s - time*330.)/2100. + h(id+.9)*.08); col += vec3(1.,.86,.6)*exp(-pow((run-.5)*30.,2.))*.6*depth;
  float end = tip - h(id+.41)*300.*k, vis = smoothstep(0.,70.,end-s);
  if (g>0 && float(i) < (g==1?joins.x:joins.y)) vis = 0.;
  float al = vis*mix(1.,.72,smoothstep(50.,420.,open)*(1.-texelFetch(path, ivec2(min(i,count-1),1), 0).z))*smoothstep(0.,60.,s);
  // 뭉친 다발은 투명도를 낮춰도 겹쳐서 진해 보인다. 색을 바탕색으로 섞어 고르게 옅어지게 한다
  float tied = smoothstep(60.,20.,way.x); col = mix(col, mix(vec3(.043), col, pow(max(0., .5+sin(asin(clamp(1.-2.*way.y,-1.,1.))/3.)), 1.25)), tied); al *= mix(1.-way.y, smoothstep(0., .05, 1.-way.y), tied); 
  al *= smoothstep(0., .6, (p.y-born.x)/born.y - h(id+.61)*.4); // 올마다 다른 높이에서 어둠 속으로부터 떠오른다
  pos = p.xy; color = vec4(col,1.)*al;
  gl_Position = vec4(p.x/view.x*2.-1., 1.-(p.y-top)/view.y*2., -p.z/900., 1.);
}`, `#version 300 es
precision highp float; uniform vec3 cut; in vec4 color; in vec2 pos; out vec4 o;${fade}
void main(){ o = color*fade(pos); if (o.a < .002) discard; }`];
  // 실 둘레에 번지는 빛
  const glow = [common + fade + `
out vec2 uv; out vec4 color;
void main(){
  int i = min(first + gl_VertexID/2, count-1); vec4 p = texelFetch(path, ivec2(i,0), 0); float open = texelFetch(path, ivec2(i,1), 0).x, s = float(i)*${STEP}.0, d = gl_VertexID%2==0 ? -1. : 1.;
  float w = 74.*k + open*.7; vec2 q = p.xy + p.zw*d*w; uv = vec2(d,0.);
  vec3 c = vec3(.95,.5,.3); if (float(i)>joins.x) c = mix(c,vec3(.35,.5,1.),.55); if (float(i)>joins.y) c = mix(c,vec3(.6,.4,1.),.4);
  vec4 sp = texelFetch(path, ivec2(i,2), 0); c = mix(c, vec3(.95,.62,.28), sp.z);
  color = vec4(c,0.)*.17*(1.-smoothstep(0.,70.,sp.x))*(1.-texelFetch(path, ivec2(i,1), 0).y)*smoothstep(0.,200.,tip-s)*smoothstep(0.,160.,s)/(1.+open/90.)*fade(q);
  gl_Position = vec4(q.x/view.x*2.-1., 1.-(q.y-top)/view.y*2., 0., 1.);
}`, `#version 300 es
precision mediump float; in vec2 uv; in vec4 color; out vec4 o; void main(){ float e = 1.-abs(uv.x); o = color*e*e*(3.-2.*e); }`];
  const make = ([v, f]) => { const p = gl.createProgram(); [[gl.VERTEX_SHADER, v], [gl.FRAGMENT_SHADER, f]].forEach(([t, src]) => { const s = gl.createShader(t); gl.shaderSource(s, src); gl.compileShader(s); if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw Error(gl.getShaderInfoLog(s)); gl.attachShader(p, s); }); gl.linkProgram(p); return { p, u: (n) => gl.getUniformLocation(p, n) }; };
  const A = make(thread), G = make(glow), tex = gl.createTexture(); gl.bindVertexArray(gl.createVertexArray());
  let pts = [], joins = [0, 0], reach = [], was = 0, at = 0, tip = 0, finish = Infinity, cut, born = [0, 1], W = 0, HH = 0, k = 1;
  function build() {
    const plan = waypoints(); if (!plan) return; W = pg.clientWidth; HH = pg.scrollHeight; k = plan.scale; finish = plan.finish ?? Infinity; cut = plan.cut; born = plan.born; pts = []; let low = 0;
    // 길의 점: [x, y, 벌어진 폭, 어두움(0~1), 베틀에 걸림(0~1), 세 갈래 사이, 금빛(0~1), 굽이의 치우침]
    const way = plan.way, ease = (t) => t * t * (3 - 2 * t);
    for (let j = 1; j < way.length; j++) {
      const [x0, y0, o0 = 0, m0 = 0, q0 = 0, ...e0] = way[j - 1], [x1, y1, o1 = 0, m1 = 0, q1 = 0, ...e1] = way[j], c = Math.max(Math.abs(y1 - y0) * 0.55, Math.min(170, Math.abs(x1 - x0) * 0.3));
      if (e1[2]) { // 굽이: 방향이 사인으로 변하는 강물 곡선. 휘는 정도가 끊기지 않는다
        const M = 400, dx = x1 - x0, dy = y1 - y0, run = (w) => { let x = 0, y = 0; const q = [[0, 0]]; for (let i = 0; i < M; i++) { const u = (i + 0.5) / M, a = w * Math.sin(Math.PI * (u + e1[2] * Math.sin(Math.PI * u) ** 2)); x += Math.sin(a) / M; y += Math.cos(a) / M; q.push([x, y]); } return q; };
        let lo = 0, hi = 1.62; for (let n = 0; n < 24; n++) { const m = (lo + hi) / 2, [x, y] = run(m).at(-1); if (x / y < Math.abs(dx) / dy) lo = m; else hi = m; }
        const q = run(lo), [ex, ey] = q.at(-1), xy = q.map(([x, y]) => [x0 + (x / ex) * dx, y0 + (y / ey) * dy]), sum = [0]; for (let i = 1; i <= M; i++) sum.push(sum[i - 1] + Math.hypot(xy[i][0] - xy[i - 1][0], xy[i][1] - xy[i - 1][1]));
        const n = Math.max(1, Math.round(sum[M] / STEP)); for (let i = 0, m = 0; i < n; i++) { const l = (i / n) * sum[M]; while (sum[m + 1] < l) m++; const f = (l - sum[m]) / (sum[m + 1] - sum[m]), x = xy[m][0] + (xy[m + 1][0] - xy[m][0]) * f, y = xy[m][1] + (xy[m + 1][1] - xy[m][1]) * f; low = Math.max(low, y); pts.push([x, y, o0 + (o1 - o0) * ease(i / n), low, m0 + (m1 - m0) * ease(i / n), q0 + (q1 - q0) * ease(i / n), 0, 0, 0]); }
        continue;
      }
      const g = document.createElementNS('http://www.w3.org/2000/svg', 'path'); g.setAttribute('d', `M${x0} ${y0}C${x0} ${y0 + c} ${x1} ${y1 - c} ${x1} ${y1}`); const len = g.getTotalLength(), n = Math.max(1, Math.round(len / STEP));
      for (let i = 0; i < n; i++) { const l = (i / n) * len, p = g.getPointAtLength(l); low = Math.max(low, p.y); pts.push([p.x, p.y, o0 + (o1 - o0) * ease(i / n), low, m0 + (m1 - m0) * ease(i / n), q0 + (q1 - q0) * ease(i / n), ...[0, 0, 1].map((q, m) => { const v = i / n, u = v + [0.035, -0.035, 0][m] * Math.sin(Math.PI * v) ** 2; return (e0[q] ?? 0) + ((e1[q] ?? 0) - (e0[q] ?? 0)) * (q ? ease(v) : u * u * u * (u * (u * 6 - 15) + 10)); })]); }
    }
    // 자로 댄 듯 곧은 곳이 없게 조금씩 흔들리고, 굵기도 느슨해졌다 조여진다
    if (plan.sway) { const [from, to, y0] = plan.sway, env = (y) => ease(Math.max(0, Math.min(1, (y - from) / 260))) * ease(Math.max(0, Math.min(1, (to - y) / 260))), raw = pts.map((p) => [p[0], p[1]]);
      pts.forEach((p, i) => { const e = env(p[3]); if (!e) return; const w = Math.min(14, i, pts.length - 1 - i); let x = 0, y = 0; for (let n = -w; n <= w; n++) { x += raw[i + n][0]; y += raw[i + n][1]; } const u = p[3] - y0; p[0] += (x / (2 * w + 1) - p[0]) * e + e * k * (10 * Math.cos(u / 290) + 5 * Math.cos(u / 137)); p[1] += (y / (2 * w + 1) - p[1]) * e; p[2] += e * k * (5 + 5 * Math.sin((i * STEP) / 210)); }); }
    // 옆으로 길게 가는 곳에서 실 끝이 내달리지 않도록 높이를 앞뒤로 고르게 편다
    let r = pts.map((p) => p[3]); for (let n = 0; n < 2; n++) { const sum = [0]; r.forEach((v) => sum.push(sum.at(-1) + v)); r = r.map((_, i) => { const w = Math.min(70, i, r.length - 1 - i); return (sum[i + w + 1] - sum[i - w]) / (2 * w + 1); }); } reach = r;
    joins = plan.joins.map((y) => pts.findIndex((p) => p[3] > y));
    const n = pts.length, d = new Float32Array(n * 12);
    pts.forEach((p, i) => { const a = pts[Math.max(0, i - 3)], b = pts[Math.min(n - 1, i + 3)], m = Math.hypot(b[0] - a[0], b[1] - a[1]) || 1;
      // 넓게 퍼진 곳에서 길의 직각으로 벌리면 길이 휠 때 바깥 올이 뒤로 접힌다. 넓을수록 옆으로만 벌린다
      const u = ease(Math.max(0, Math.min(1, (p[2] - 50) / 110))), nx = -(b[1] - a[1]) / m * (1 - u) - u, ny = (b[0] - a[0]) / m * (1 - u), l = Math.hypot(nx, ny) || 1; d.set([p[0], p[1], nx / l, ny / l], i * 4); d[(n + i) * 4] = p[2]; d[(n + i) * 4 + 1] = p[4]; d[(n + i) * 4 + 2] = p[5]; d.set(p.slice(6, 9), (n * 2 + i) * 4); });
    gl.bindTexture(gl.TEXTURE_2D, tex); gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA32F, n, 3, 0, gl.RGBA, gl.FLOAT, d); [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER].forEach((q) => gl.texParameteri(gl.TEXTURE_2D, q, gl.NEAREST));
    if (still) draw(0);
  }
  function draw(t) {
    if (!pts.length) return; const h = Math.min(innerHeight + PAD * 2, HH), top = Math.max(0, Math.min(scrollY - PAD, HH - h)), r = Math.min(devicePixelRatio || 1, 2), w = Math.round(W * r), hh = Math.round(h * r);
    if (canvas.width !== w || canvas.height !== hh) { canvas.width = w; canvas.height = hh; canvas.style.width = `${W}px`; canvas.style.height = `${h}px`; }
    canvas.style.transform = `translateY(${top}px)`; gl.viewport(0, 0, w, hh); gl.clearColor(0, 0, 0, 0); gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    let a = 0, b = pts.length - 1; while (a < b && pts[a][3] < top - 60) a++; while (b > a && pts[b][1] > top + h + 60) b--; b = Math.min(b, Math.ceil(tip)); const n = b - a + 1; if (n < 3) return;
    const pass = (q) => { gl.useProgram(q.p); gl.uniform1i(q.u('count'), pts.length); gl.uniform1i(q.u('first'), a); gl.uniform1f(q.u('time'), t); gl.uniform1f(q.u('tip'), tip * STEP); gl.uniform1f(q.u('k'), k); gl.uniform1f(q.u('top'), top); gl.uniform2f(q.u('view'), W, h); gl.uniform2f(q.u('joins'), joins[0], joins[1]); gl.uniform2f(q.u('born'), ...born); gl.uniform3f(q.u('cut'), ...(cut ?? [1e9, 0, 0])); };
    gl.enable(gl.BLEND); gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
    gl.disable(gl.DEPTH_TEST); pass(G); gl.drawArrays(gl.TRIANGLE_STRIP, 0, n * 2);
    gl.enable(gl.DEPTH_TEST); gl.depthFunc(gl.LEQUAL); pass(A); gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, n * 2, N);
  }
  // 스크롤 위치에서 실 끝이 있어야 할 자리. 마지막 2400px에서는 조금씩 앞서 내려가 finish가 화면에 들어올 때 끝에 닿는다.
  function goal() {
    const see = scrollY + innerHeight, lead = innerHeight * 0.2, last = reach.length - 1, full = reach[last] + 460 * k; let y = see - lead;
    if (finish < Infinity) { const u = Math.max(0, Math.min(1, (see - finish + 2400) / 2400)); y += u ** 1.5 * (full - finish + lead); }
    if (y >= reach[last]) return last + (Math.min(y, full) - reach[last]) / STEP;
    let lo = 0, hi = last; while (lo < hi) { const m = (lo + hi) >> 1; if (reach[m] < y) lo = m + 1; else hi = m; } return lo;
  }
  let raf = 0;
  function frame(t) {
    raf = 0; if (document.hidden) return;
    const dt = Math.min(50, t - was) / 16.7; was = t;
    const jump = Math.abs(scrollY - at) > innerHeight * 0.6, cap = Math.max(3 * dt, (Math.abs(scrollY - at) * 2.5) / STEP); at = scrollY; // 실 끝은 스크롤의 2.5배보다 빨리 움직이지 않는다. 한 번에 건너뛰었을 때만 바로 옮긴다
    if (pts.length) { const d = goal() - tip; tip = jump || Math.abs(d) > 500 ? tip + d : tip + Math.max(-cap, Math.min(cap, d * (1 - Math.exp(-0.1 * dt)))); draw(t / 1000); }
    raf = requestAnimationFrame(frame);
  }
  if (still) { tip = 1e6; addEventListener('scroll', () => draw(0), { passive: true }); }
  else {
    raf = requestAnimationFrame(frame);
    document.addEventListener('visibilitychange', () => { if (!document.hidden && !raf) { was = performance.now(); raf = requestAnimationFrame(frame); } });
  }
  let wait; new ResizeObserver(() => { clearTimeout(wait); wait = setTimeout(build, 120); }).observe(pg);
}
