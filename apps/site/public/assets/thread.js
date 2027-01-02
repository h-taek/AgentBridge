function silk(T,Y,mt,et){const t=T.getContext("webgl2",{antialias:!0,alpha:!0,premultipliedAlpha:!0});if(!t)return;const w=8,ut=600,ot=220,it=`#version 300 es
precision highp float; precision highp int;
uniform highp sampler2D path; uniform int count, first; uniform float time, tip, k; uniform vec2 view, joins; uniform float top; uniform vec3 cut; uniform vec2 born;
float h(float n){ return fract(sin(n*127.1+11.7)*43758.5453); }`,nt=`
float fade(vec2 p){ float y = cut.x + cut.z*(p.x-cut.y); return 1.-smoothstep(y-6., y+5., p.y); }`,pt=`
// \uC138 \uAC08\uB798\uB85C \uAC08\uB77C\uC9C8 \uB54C \uAC08\uB798\uB9C8\uB2E4 \uC606\uC73C\uB85C \uBE44\uD0A4\uB294 \uAC70\uB9AC
float off(int i, int g){ vec2 e = texelFetch(path, ivec2(clamp(i, 0, count-1),2), 0).xy; return g==0 ? -e.x : g==2 ? e.y : 0.; }
vec3 at(int i, float f, int g){
  i = clamp(i, 0, count-1); vec4 p = texelFetch(path, ivec2(i,0), 0); vec4 st = texelFetch(path, ivec2(i,1), 0); float open = st.x;
  float s = float(i)*${w}.0, a = h(f), b = h(f+.31), c = h(f+.73), t = time;
  float loose = exp(-max(0., tip-s)/110.); open += loose*46.*k;
  float plies = smoothstep(joins.x-12., joins.x+12., float(i));
  float A = (s+85.*sin(s/290.)+30.*sin(s/127.))/(80.*k) - t*.35 + float(g)*2.0944, B = A*1.9 + a*6.283, r = sqrt(b);
  vec2 o = vec2(sin(A),cos(A))*9.*k*plies + vec2(sin(B),cos(B))*8.*k*r;
  float side = (a+b+c-1.5)*1.35;
  float wave = sin(s/(150.+190.*b)+c*6.283+t*(.25+.3*a))*.5 + sin(s/(61.+70.*c)+a*6.283-t*.4)*.16;
  o.x += open*(side + wave*.55); o.y += open*.5*cos(s/210.+b*6.283+t*.2);
  if (c > .91) { o.x += k*20.*sin(s/(90.+80.*a)+b*6.283+t*.5); o.y += k*14.*cos(s/110.+a*6.283); }
  float u = a+b+c, rank = u<1. ? u*u*u/6. : u<2. ? (-2.*u*u*u+9.*u*u-9.*u+3.)/6. : 1.-pow(3.-u,3.)/6.; // \uB2E4\uBC1C \uC548\uC758 \uC21C\uC11C \uADF8\uB300\uB85C \uD3BC\uCCD0 \uC11C\uB85C \uC5C7\uAC08\uB9AC\uC9C0 \uC54A\uB294\uB2E4
  o = mix(o, vec2((rank-.5)*st.x*2.2 + sin(s/90.+t*.8+a*6.283)*.6, (h(f+.47)-.5)*16.), st.z);
  // \uAC08\uB798\uB294 \uC800\uB9C8\uB2E4\uC758 \uAE38\uACFC \uADF8 \uC9C1\uAC01\uC744 \uC4F4\uB2E4
  vec4 sp = texelFetch(path, ivec2(i,2), 0); o.x += k*11.*sin(s/(170.+45.*float(g))+float(g)*2.4+t*.12)*smoothstep(0.,120.,sp.x);
  if (sp.x+sp.y > .5) { vec2 T = vec2(p.w,-p.z)*48. + vec2(off(i+3,g)-off(i-3,g), 0.); p.zw = normalize(vec2(-T.y, T.x)); }
  return vec3(p.xy + p.zw*o.x + vec2(off(i,g), 0.), o.y);
}`,xt=[it+pt+`
out vec4 color; out vec2 pos;
void main(){
  int f = gl_InstanceID, i = first + gl_VertexID/2, g = f%3; float id = float(f), a = h(id+.17), b = h(id+.57), s = float(i)*${w}.0;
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
  // \uBB49\uCE5C \uB2E4\uBC1C\uC740 \uD22C\uBA85\uB3C4\uB97C \uB0AE\uCDB0\uB3C4 \uACB9\uCCD0\uC11C \uC9C4\uD574 \uBCF4\uC778\uB2E4. \uC0C9\uC744 \uBC14\uD0D5\uC0C9\uC73C\uB85C \uC11E\uC5B4 \uACE0\uB974\uAC8C \uC605\uC5B4\uC9C0\uAC8C \uD55C\uB2E4
  float tied = smoothstep(60.,20.,way.x); col = mix(col, mix(vec3(.043), col, pow(max(0., .5+sin(asin(clamp(1.-2.*way.y,-1.,1.))/3.)), 1.25)), tied); al *= mix(1.-way.y, smoothstep(0., .05, 1.-way.y), tied); 
  al *= smoothstep(0., .6, (p.y-born.x)/born.y - h(id+.61)*.4); // \uC62C\uB9C8\uB2E4 \uB2E4\uB978 \uB192\uC774\uC5D0\uC11C \uC5B4\uB460 \uC18D\uC73C\uB85C\uBD80\uD130 \uB5A0\uC624\uB978\uB2E4
  pos = p.xy; color = vec4(col,1.)*al;
  gl_Position = vec4(p.x/view.x*2.-1., 1.-(p.y-top)/view.y*2., -p.z/900., 1.);
}`,`#version 300 es
precision highp float; uniform vec3 cut; in vec4 color; in vec2 pos; out vec4 o;${nt}
void main(){ o = color*fade(pos); if (o.a < .002) discard; }`],vt=[it+nt+`
out vec2 uv; out vec4 color;
void main(){
  int i = min(first + gl_VertexID/2, count-1); vec4 p = texelFetch(path, ivec2(i,0), 0); float open = texelFetch(path, ivec2(i,1), 0).x, s = float(i)*${w}.0, d = gl_VertexID%2==0 ? -1. : 1.;
  float w = 74.*k + open*.7; vec2 q = p.xy + p.zw*d*w; uv = vec2(d,0.);
  vec3 c = vec3(.95,.5,.3); if (float(i)>joins.x) c = mix(c,vec3(.35,.5,1.),.55); if (float(i)>joins.y) c = mix(c,vec3(.6,.4,1.),.4);
  vec4 sp = texelFetch(path, ivec2(i,2), 0); c = mix(c, vec3(.95,.62,.28), sp.z);
  color = vec4(c,0.)*.17*(1.-smoothstep(0.,70.,sp.x))*(1.-texelFetch(path, ivec2(i,1), 0).y)*smoothstep(0.,200.,tip-s)*smoothstep(0.,160.,s)/(1.+open/90.)*fade(q);
  gl_Position = vec4(q.x/view.x*2.-1., 1.-(q.y-top)/view.y*2., 0., 1.);
}`,`#version 300 es
precision mediump float; in vec2 uv; in vec4 color; out vec4 o; void main(){ float e = 1.-abs(uv.x); o = color*e*e*(3.-2.*e); }`],at=([l,h])=>{const s=t.createProgram();return[[t.VERTEX_SHADER,l],[t.FRAGMENT_SHADER,h]].forEach(([n,f])=>{const a=t.createShader(n);if(t.shaderSource(a,f),t.compileShader(a),!t.getShaderParameter(a,t.COMPILE_STATUS))throw Error(t.getShaderInfoLog(a));t.attachShader(s,a)}),t.linkProgram(s),{p:s,u:n=>t.getUniformLocation(s,n)}},dt=at(xt),yt=at(vt),Mt=t.createTexture();t.bindVertexArray(t.createVertexArray());let u=[],q=[0,0],L=[],W=0,Q=0,F=0,O=1/0,ct,st=[0,1],C=0,J=0,D=1;function gt(){const l=mt();if(!l)return;C=Y.clientWidth,J=Y.scrollHeight,D=l.scale,O=l.finish??1/0,ct=l.cut,st=l.born,u=[];let h=0;const s=l.way,n=e=>e*e*(3-2*e);for(let e=1;e<s.length;e++){const[i,p,o=0,v=0,c=0,...M]=s[e-1],[d,y,$=0,j=0,N=0,...E]=s[e],lt=Math.max(Math.abs(y-p)*.55,Math.min(170,Math.abs(d-i)*.3));if(E[2]){const X=d-i,k=y-p,I=r=>{let m=0,R=0;const P=[[0,0]];for(let V=0;V<400;V++){const G=(V+.5)/400,ft=r*Math.sin(Math.PI*(G+E[2]*Math.sin(Math.PI*G)**2));m+=Math.sin(ft)/400,R+=Math.cos(ft)/400,P.push([m,R])}return P};let U=0,z=1.62;for(let r=0;r<24;r++){const m=(U+z)/2,[R,P]=I(m).at(-1);R/P<Math.abs(X)/k?U=m:z=m}const A=I(U),[Tt,Et]=A.at(-1),g=A.map(([r,m])=>[i+r/Tt*X,p+m/Et*k]),_=[0];for(let r=1;r<=400;r++)_.push(_[r-1]+Math.hypot(g[r][0]-g[r-1][0],g[r][1]-g[r-1][1]));const B=Math.max(1,Math.round(_[400]/w));for(let r=0,m=0;r<B;r++){const R=r/B*_[400];for(;_[m+1]<R;)m++;const P=(R-_[m])/(_[m+1]-_[m]),V=g[m][0]+(g[m+1][0]-g[m][0])*P,G=g[m][1]+(g[m+1][1]-g[m][1])*P;h=Math.max(h,G),u.push([V,G,o+($-o)*n(r/B),h,v+(j-v)*n(r/B),c+(N-c)*n(r/B),0,0,0])}continue}const tt=document.createElementNS("http://www.w3.org/2000/svg","path");tt.setAttribute("d",`M${i} ${p}C${i} ${p+lt} ${d} ${y-lt} ${d} ${y}`);const ht=tt.getTotalLength(),S=Math.max(1,Math.round(ht/w));for(let b=0;b<S;b++){const X=b/S*ht,k=tt.getPointAtLength(X);h=Math.max(h,k.y),u.push([k.x,k.y,o+($-o)*n(b/S),h,v+(j-v)*n(b/S),c+(N-c)*n(b/S),...[0,0,1].map((I,U)=>{const z=b/S,A=z+[.035,-.035,0][U]*Math.sin(Math.PI*z)**2;return(M[I]??0)+((E[I]??0)-(M[I]??0))*(I?n(z):A*A*A*(A*(A*6-15)+10))})])}}if(l.sway){const[e,i,p]=l.sway,o=c=>n(Math.max(0,Math.min(1,(c-e)/260)))*n(Math.max(0,Math.min(1,(i-c)/260))),v=u.map(c=>[c[0],c[1]]);u.forEach((c,M)=>{const d=o(c[3]);if(!d)return;const y=Math.min(14,M,u.length-1-M);let $=0,j=0;for(let E=-y;E<=y;E++)$+=v[M+E][0],j+=v[M+E][1];const N=c[3]-p;c[0]+=($/(2*y+1)-c[0])*d+d*D*(10*Math.cos(N/290)+5*Math.cos(N/137)),c[1]+=(j/(2*y+1)-c[1])*d,c[2]+=d*D*(5+5*Math.sin(M*w/210))})}let f=u.map(e=>e[3]);for(let e=0;e<2;e++){const i=[0];f.forEach(p=>i.push(i.at(-1)+p)),f=f.map((p,o)=>{const v=Math.min(70,o,f.length-1-o);return(i[o+v+1]-i[o-v])/(2*v+1)})}L=f,q=l.joins.map(e=>u.findIndex(i=>i[3]>e));const a=u.length,x=new Float32Array(a*12);u.forEach((e,i)=>{const p=u[Math.max(0,i-3)],o=u[Math.min(a-1,i+3)],v=Math.hypot(o[0]-p[0],o[1]-p[1])||1,c=n(Math.max(0,Math.min(1,(e[2]-50)/110))),M=-(o[1]-p[1])/v*(1-c)-c,d=(o[0]-p[0])/v*(1-c),y=Math.hypot(M,d)||1;x.set([e[0],e[1],M/y,d/y],i*4),x[(a+i)*4]=e[2],x[(a+i)*4+1]=e[4],x[(a+i)*4+2]=e[5],x.set(e.slice(6,9),(a*2+i)*4)}),t.bindTexture(t.TEXTURE_2D,Mt),t.texImage2D(t.TEXTURE_2D,0,t.RGBA32F,a,3,0,t.RGBA,t.FLOAT,x),[t.TEXTURE_MIN_FILTER,t.TEXTURE_MAG_FILTER].forEach(e=>t.texParameteri(t.TEXTURE_2D,e,t.NEAREST)),et&&K(0)}function K(l){if(!u.length)return;const h=Math.min(innerHeight+ot*2,J),s=Math.max(0,Math.min(scrollY-ot,J-h)),n=Math.min(devicePixelRatio||1,2),f=Math.round(C*n),a=Math.round(h*n);(T.width!==f||T.height!==a)&&(T.width=f,T.height=a,T.style.width=`${C}px`,T.style.height=`${h}px`),T.style.transform=`translateY(${s}px)`,t.viewport(0,0,f,a),t.clearColor(0,0,0,0),t.clear(t.COLOR_BUFFER_BIT|t.DEPTH_BUFFER_BIT);let x=0,e=u.length-1;for(;x<e&&u[x][3]<s-60;)x++;for(;e>x&&u[e][1]>s+h+60;)e--;e=Math.min(e,Math.ceil(F));const i=e-x+1;if(i<3)return;const p=o=>{t.useProgram(o.p),t.uniform1i(o.u("count"),u.length),t.uniform1i(o.u("first"),x),t.uniform1f(o.u("time"),l),t.uniform1f(o.u("tip"),F*w),t.uniform1f(o.u("k"),D),t.uniform1f(o.u("top"),s),t.uniform2f(o.u("view"),C,h),t.uniform2f(o.u("joins"),q[0],q[1]),t.uniform2f(o.u("born"),...st),t.uniform3f(o.u("cut"),...ct??[1e9,0,0])};t.enable(t.BLEND),t.blendFunc(t.ONE,t.ONE_MINUS_SRC_ALPHA),t.disable(t.DEPTH_TEST),p(yt),t.drawArrays(t.TRIANGLE_STRIP,0,i*2),t.enable(t.DEPTH_TEST),t.depthFunc(t.LEQUAL),p(dt),t.drawArraysInstanced(t.TRIANGLE_STRIP,0,i*2,ut)}function wt(){const l=scrollY+innerHeight,h=innerHeight*.2,s=L.length-1,n=L[s]+460*D;let f=l-h;if(O<1/0){const e=Math.max(0,Math.min(1,(l-O+2400)/2400));f+=e**1.5*(n-O+h)}if(f>=L[s])return s+(Math.min(f,n)-L[s])/w;let a=0,x=s;for(;a<x;){const e=a+x>>1;L[e]<f?a=e+1:x=e}return a}let H=0;function Z(l){if(H=0,document.hidden)return;const h=Math.min(50,l-W)/16.7;W=l;const s=Math.abs(scrollY-Q)>innerHeight*.6,n=Math.max(3*h,Math.abs(scrollY-Q)*2.5/w);if(Q=scrollY,u.length){const f=wt()-F;F=s||Math.abs(f)>500?F+f:F+Math.max(-n,Math.min(n,f*(1-Math.exp(-.1*h)))),K(l/1e3)}H=requestAnimationFrame(Z)}et?(F=1e6,addEventListener("scroll",()=>K(0),{passive:!0})):(H=requestAnimationFrame(Z),document.addEventListener("visibilitychange",()=>{!document.hidden&&!H&&(W=performance.now(),H=requestAnimationFrame(Z))}));let rt;new ResizeObserver(()=>{clearTimeout(rt),rt=setTimeout(gt,120)}).observe(Y)}
