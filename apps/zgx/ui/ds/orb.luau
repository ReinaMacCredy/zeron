local Figure = require("@self/figure")

-- The mark of a chat under way: one of 25 small figures, the family its agent's, the one in it the chat's own.
-- Shapes and timings: AICSS Orbs (MIT, THIRD_PARTY_NOTICES.md), raised in contrast for a 16 point slot.
local M = {}

type Family = "lattice" | "ring" | "globe" | "morph" | "lens"
export type Variant = { family: Family, at: number }
export type Props = { variant: Variant, size: number?, ink: string?, held: boolean? }

local FAMILIES: { Family } = { "lattice", "ring", "globe", "morph", "lens" }
-- Each agent's family by its place here, the sixth back at the first. (Fixed, so a chat's figure is the same on every device.)
local AGENTS = {
	"claude-code",
	"codex",
	"devin",
	"cursor",
	"grok",
	"antigravity",
	"opencode",
	"pi",
	"hermes",
	"omp",
	"fx",
	"muse",
}

local LOOPS: { [Family]: { Figure.Loop } } = {
	lattice = {
		{ cycle = 1.7, frames = 34, fps = 20 },
		{ cycle = 1.7, frames = 34, fps = 20 },
		{ cycle = 1.7, frames = 34, fps = 20 },
		{ cycle = 1.6, frames = 32, fps = 20 },
		{ cycle = 1.7, frames = 34, fps = 20 },
	},
	ring = {
		{ cycle = 1.6, frames = 8, fps = 5 },
		{ cycle = 2, frames = 40, fps = 20 },
		{ cycle = 1.8, frames = 36, fps = 20 },
		{ cycle = 1.6, frames = 32, fps = 20 },
		{ cycle = 1.8, frames = 36, fps = 20 },
	},
	globe = {
		{ cycle = 4.5 / 8, frames = 17, fps = 30 },
		{ cycle = 3.6 / 8, frames = 14, fps = 30 },
		{ cycle = 1.4, frames = 42, fps = 30 },
		{ cycle = 1.4, frames = 42, fps = 30 },
		{ cycle = 3.6, frames = 72, fps = 20 },
	},
	morph = {
		{ cycle = 4.8, frames = 96, fps = 20, still = { { 0, 0.24 }, { 1.2, 1.44 }, { 2.4, 2.64 }, { 3.6, 3.84 } } },
		{ cycle = 2.4, frames = 48, fps = 20 },
		{ cycle = 1.2, frames = 36, fps = 30, still = { { 0, 0.24 } } },
		{ cycle = 2.4, frames = 48, fps = 20 },
		{ cycle = 2.8, frames = 84, fps = 30, still = { { 0, 0.26 }, { 1.07, 1.66 }, { 2.47, 2.8 } } },
	},
	lens = {
		{ cycle = 4, frames = 80, fps = 20 },
		{ cycle = 1.1, frames = 33, fps = 30 },
		{ cycle = 1.4, frames = 42, fps = 30, rest = 0.875 },
		{ cycle = 3.6, frames = 72, fps = 20 },
		{ cycle = 2.8, frames = 56, fps = 20 },
	},
}

local COMMON = [[
// CSS's cubic-bezier(c.x, c.y, c.z, c.w) at x.
fn zr_ease(x:f32,c:vec4<f32>)->f32 {
 let g=clamp(x,0.,1.);
 var lo=0.; var hi=1.; var t=g;
 for (var i=0;i<12;i++) {
  let u=1.-t;
  if 3.*u*u*t*c.x+3.*u*t*t*c.z+t*t*t<g { lo=t; } else { hi=t; }
  t=.5*(lo+hi);
 }
 let u=1.-t;
 return 3.*u*u*t*c.y+3.*u*t*t*c.w+t*t*t;
}
// A dot of radius r, d from its centre, laid over what is there; s: pixels to a unit.
fn zr_dot(a:f32,d:f32,r:f32,alpha:f32,s:f32)->f32 {
 let c=clamp(.5-(d-r)*s,0.,1.)*alpha;
 return a+c*(1.-a);
}
// The same, out of focus by b.
fn zr_soft(a:f32,d:f32,r:f32,b:f32,alpha:f32,s:f32)->f32 {
 if b<.12 { return zr_dot(a,d,r,alpha,s); }
 let mid=1.-exp(-r*r/(2.*b*b));
 let c=mid*(1.+exp(-1.7*r/b))/(1.+exp(1.7*(d-r)/b))*alpha;
 return a+c*(1.-a);
}
]]

local FILL = [[
fn fill(input:FillInput)->vec4<f32> {
 let ink=input.params[0];
 let v=i32(input.params[1].x+.5);
 let k=min(input.size.x,input.size.y)*%s/28.;
 let q=(input.p-input.size*.5)/k;
 let s=k*input.scale;
 let T=input.time;
 var a=0.;
%s
 return vec4(ink.rgb,ink.a*a);
}
]]

local BODY: { [Family]: { zoom: number, fns: string, fill: string } } = {
	lattice = {
		zoom = 1.5,
		fns = "",
		fill = [[
 var rims=array<f32,9>(0.,1.,2.,7.,-1.,3.,6.,5.,4.);
 for (var i=0;i<9;i++) {
  let at=vec2(f32(i%3),f32(i/3))-1.;
  let rim=rims[i];
  let comet=v==2||v==4;
  var late=0.; var dur=1.7;
  if v==0 { late=length(at)*.7-select(0.,.18,i==4); }
  if v==1 { late=(at.x+at.y+2.)/4.*1.5; }
  if v==2 { late=-(8.-rim)/8.*1.7; }
  if v==3 { late=(at.x+1.)*.55; dur=1.6; }
  if v==4 { late=-fract(rim*3./8.)*1.7; }
  let p=fract((T-late)/dur);
  var lit=0.;
  if comet { lit=max(0.,1.-p/.45); }
  else { lit=zr_ease(1.-abs(p-.28)/.28,vec4(.66,0.,.34,1.)); }
  if comet&&rim<0. { a=zr_dot(a,length(q-at*6.),1.5,.2,s); }
  else { a=zr_dot(a,length(q-at*6.),1.5*(1.+select(.18,.2,comet)*lit),mix(.34,1.,lit),s); }
 }]],
	},
	ring = {
		zoom = 1.22,
		fns = [[
fn zr_comet(p:f32)->f32 {
 let io=vec4(.42,0.,.58,1.);
 if p<.12 { return mix(.24,1.,zr_ease(p/.12,io)); }
 if p<.35 { return mix(1.,.62,zr_ease((p-.12)/.23,vec4(.33,1.,.68,1.))); }
 if p<.6 { return mix(.62,.28,zr_ease((p-.35)/.25,io)); }
 return mix(.28,.24,zr_ease((p-.6)/.4,io));
}
]],
		fill = [[
 for (var i=0;i<8;i++) {
  let n=f32(i);
  let c=n/8.*6.2831853-1.5707963;
  let d=length(q-vec2(cos(c),sin(c))*8.);
  let io=vec4(.42,0.,.58,1.);
  var r=1.85; var o=1.;
  if v==0 { o=select(.32,1.,fract((T+.02)/1.6+(7.-n)/8.)<.12); }
  if v==1 {
   let e=zr_ease(1.-abs(fract(T/2.+(7.-n)/8.)-.5)*2.,io);
   o=mix(.28,1.,e); r=1.85*mix(.7,1.15,e);
  }
  if v==2 { o=zr_comet(fract(T/1.8+(7.-n)/8.)); }
  if v==3 { o=mix(.28,1.,zr_ease(abs(fract(T/1.6+f32(i%2)*.5)-.5)*2.,io)); }
  if v==4 { o=zr_comet(fract((T+fract(n*3./8.)*2.2)/1.8)); }
  a=zr_dot(a,d,r,o,s);
 }]],
	},
	globe = {
		zoom = 1.32,
		fns = [[
// How far the ring n has turned by T where the rings take turns, half a turn each.
fn zr_turn(T:f32,n:i32,slot:i32)->f32 {
 let u=clamp((T-f32(slot)*.28)/.21,0.,1.);
 return u*3.14159265*select(-1.,1.,n%2==1);
}
]],
		fill = [[
 let tau=6.2831853;
 var size=1.; var spin=0.;
 if v==4 {
  var ts=array<f32,9>(0.,.19,.25,.44,.5,.69,.75,.94,1.);
  var ss=array<f32,9>(1.,1.,.9,.9,.8,.8,.9,.9,1.);
  var ws=array<f32,9>(0.,.4,1.5708,1.9708,3.14159,3.54159,4.71239,5.11239,6.2831853);
  let p=fract(T/3.6);
  for (var i=0;i<8;i++) {
   if p>=ts[i]&&p<ts[i+1] {
    let u=(p-ts[i])/(ts[i+1]-ts[i]);
    size=mix(ss[i],ss[i+1],u); spin=mix(ws[i],ws[i+1],u);
   }
  }
 }
 var slots=array<i32,5>(3,1,0,2,4);
 for (var n=0;n<5;n++) {
  let lat=radians(52.-26.*f32(n));
  let y=sin(lat)*8.5*size; let r=cos(lat)*8.5*size;
  var w=spin;
  if v==0 { w=T/4.5*tau; }
  if v==1 { w=T/3.6*tau*select(1.,-1.,n%2==1); }
  if v==2 { w=zr_turn(T,n,n); }
  if v==3 { w=zr_turn(T,n,slots[n]); }
  for (var j=0;j<8;j++) {
   let lon=f32(j)/8.*tau+w;
   let x=cos(lon)*r; let z=sin(lon)*r;
   let ct=cos(.2443461); let st=sin(.2443461);
   let at=vec2(x,-(y*ct-z*st));
   let near=clamp(((y*st+z*ct)/8.5+.15)/1.15,0.,1.);
   a=zr_dot(a,length(q-at),1.25,.14+.86*near,s);
  }
 }]],
	},
	morph = {
		zoom = 1.35,
		fns = [[
fn zr_side(t:f32,a:vec2<f32>,b:vec2<f32>,c:vec2<f32>,d:vec2<f32>)->vec2<f32> {
 let f=fract(t); let n=i32(floor(t))%4;
 if n==0 { return mix(a,b,f); }
 if n==1 { return mix(b,c,f); }
 if n==2 { return mix(c,d,f); }
 return mix(d,a,f);
}
// The dot i's place in a shape: 0 a circle, 1 a square, 2 a diamond, 3 a knot at the middle.
fn zr_shape(shape:i32,i:f32,turn:f32)->vec2<f32> {
 if shape==1 { let h=5.95; return zr_side(i/2.+.5,vec2(-h,-h),vec2(h,-h),vec2(h,h),vec2(-h,h)); }
 if shape==2 { return zr_side(i/2.,vec2(0.,-7.),vec2(7.,0.),vec2(0.,7.),vec2(-7.,0.)); }
 let c=i/8.*6.2831853-1.5707963+turn;
 return vec2(cos(c),sin(c))*select(7.,1.5,shape==3);
}
]],
		fill = [[
 let quick=vec4(.4,0.,.2,1.);
 let at4=T/1.2;
 let leg=i32(floor(at4))%4;
 let e=zr_ease((fract(at4)-.2)/.8,quick);
 for (var i=0;i<8;i++) {
  let n=f32(i);
  var c=vec2(0.); var o=1.;
  if v==4 {
   let p=fract((T+n*.01)/2.8);
   let m=zr_ease((p-.12)/.26,quick)-zr_ease((p-.62)/.26,quick);
   let home=zr_shape(0,n,0.);
   c=vec2(home.x*(1.-2.*m),home.y);
   o=1.-.6*abs(home.x)/7.*m;
  } else if v==2 {
   c=mix(zr_shape(0,n,0.),zr_shape(0,n,1.5707963),e);
  } else {
   var sa=0; var sb=0;
   if v==0 { var legs=array<i32,5>(0,1,2,1,0); sa=legs[leg]; sb=legs[leg+1]; }
   if v==1 { sa=select(0,3,leg%2==1); sb=select(3,0,leg%2==1); }
   if v==3 { sa=select(0,2,leg%2==1); sb=select(2,0,leg%2==1); }
   c=mix(zr_shape(sa,n,0.),zr_shape(sb,n,0.),e);
   if v!=0 {
    let w=T/9.6*6.2831853;
    c=vec2(c.x*cos(w)-c.y*sin(w),c.x*sin(w)+c.y*cos(w));
   }
  }
  a=zr_dot(a,length(q-c),1.5,o,s);
 }]],
	},
	lens = {
		zoom = 1.15,
		fns = [[
fn zr_breathe(a:f32,q:vec2<f32>,p:f32,s:f32)->f32 {
 let e=zr_ease(1.-abs(p-.5)*2.,vec4(.42,0.,.58,1.));
 let k=mix(1.2,.98,e);
 return zr_soft(a,length(q),3.5*k,mix(2.4,1.6,e)*k,mix(.16,.32,e),s);
}
]],
		fill = [[
 if v==0 {
  var ts=array<f32,7>(0.,.12,.22,.38,.58,.82,1.);
  var os=array<f32,7>(.05,1.,1.,.3,.1,.05,.05);
  var bs=array<f32,7>(2.,0.,0.,1.2,1.8,2.,2.);
  var ks=array<f32,7>(1.12,1.,1.,1.06,1.1,1.12,1.12);
  for (var i=0;i<4;i++) {
   let c=radians(-135.+90.*f32(i));
   let p=fract(T/4.-f32(i)/4.);
   for (var j=0;j<6;j++) {
    if p>=ts[j]&&p<ts[j+1] {
     var u=(p-ts[j])/(ts[j+1]-ts[j]);
     if j==0||j==2||j==3 { u=zr_ease(u,vec4(.4,0.,.2,1.)); }
     let k=mix(ks[j],ks[j+1],u);
     a=zr_soft(a,length(q-vec2(cos(c),sin(c))*6.363961),3.*k,mix(bs[j],bs[j+1],u)*k,mix(os[j],os[j+1],u),s);
    }
   }
  }
 }
 if v==1 {
  for (var i=0;i<3;i++) {
   let p=fract(T/3.3+f32(i)/3.);
   let far=1.-abs(p-.5)*2.;
   let w=p*6.2831853;
   let o=select(mix(.55,.28,far*2.-1.),mix(1.,.55,far*2.),far<.5);
   let b=select(mix(1.3,2.4,far*2.-1.),mix(0.,1.3,far*2.),far<.5);
   let k=select(mix(.82,.66,far*2.-1.),mix(1.,.82,far*2.),far<.5);
   a=zr_soft(a,length(q-vec2(-sin(w),cos(w))*6.5),3.5*k,b*k,o,s);
  }
 }
 if v==2 {
  // (Between two drops nothing else would be left to see.)
  a=zr_dot(a,length(q),2.1,.6,s);
  var ts=array<f32,5>(0.,.08,.24,.42,.62);
  var os=array<f32,5>(0.,1.,1.,.1,0.);
  var bs=array<f32,5>(0.,0.,0.,1.8,2.8);
  var ks=array<f32,5>(.35,.55,.72,1.5,2.4);
  for (var i=0;i<3;i++) {
   let p=fract(T/4.2+f32(i)/3.);
   for (var j=0;j<4;j++) {
    if p>=ts[j]&&p<ts[j+1] {
     var u=(p-ts[j])/(ts[j+1]-ts[j]);
     if j==0 { u=zr_ease(u,vec4(0.,0.,.2,1.)); }
     if j==2 { u=zr_ease(u,vec4(.16,1.,.3,1.)); }
     let k=mix(ks[j],ks[j+1],u);
     a=zr_soft(a,length(q),3.5*k,mix(bs[j],bs[j+1],u)*k,mix(os[j],os[j+1],u),s);
    }
   }
  }
 }
 if v==3 {
  let third=T/1.2; let n=i32(floor(third))%3;
  var c=array<vec2<f32>,4>(vec2(0.,-5.),vec2(4.3,2.5),vec2(-4.3,2.5),vec2(0.,-5.));
  let u=clamp((fract(third)-.3)/.7,0.,1.);
  let e=select(.5+.5*zr_ease(u*2.-1.,vec4(.33,1.,.68,1.)),.5*zr_ease(u*2.,vec4(.55,0.,1.,.45)),u<.5);
  let off=1.-abs(e-.5)*2.;
  let k=1.-.28*off;
  a=zr_soft(a,length(q-mix(c[n],c[n+1],e)),3.5*k,.8*off*k,1.,s);
  a=zr_breathe(a,q,fract(T/3.6),s);
 }
 if v==4 {
  var ts=array<f32,5>(0.,.22,.37,.52,.7);
  var xs=array<f32,5>(-11.,-1.,0.,1.,11.);
  for (var i=0;i<2;i++) {
   let p=fract(T/2.8+f32(i)/2.);
   for (var j=0;j<4;j++) {
    if p>=ts[j]&&p<ts[j+1] {
     var u=(p-ts[j])/(ts[j+1]-ts[j]);
     if j==0||j==3 { u=zr_ease(u,vec4(.33,1.,.68,1.)); }
     var here=1.;
     if j==0 { here=u; }
     if j==3 { here=1.-u; }
     let k=mix(.55,1.,here);
     a=zr_soft(a,length(q-vec2(mix(xs[j],xs[j+1],u),0.)),3.5*k,2.4*(1.-here)*k,here,s);
    }
   }
  }
  a=zr_breathe(a,q,fract(T/2.8),s);
 }]],
	},
}

-- Declared as the app opens, so each has compiled by its first chat.
local SHADERS: { [Family]: any } = {}
for family, b in BODY do
	SHADERS[family] = ui.shader(COMMON .. b.fns .. string.format(FILL, tostring(b.zoom), b.fill))
end

local function hash(text: string): number
	local h = 5381
	for i = 1, #text do
		h = (h * 33 + string.byte(text, i)) % 4294967296
	end
	return h
end

local PLACE: { [string]: number } = {}
for i, name in AGENTS do
	PLACE[name] = i - 1
end

local given: { [string]: Variant } = {}
function M.of(harness: string?, chat: string): Variant
	local agent = harness or ""
	local key = `{agent}|{chat}`
	local variant = given[key]
	if not variant then
		variant = { family = FAMILIES[(PLACE[agent] or hash(agent)) % #FAMILIES + 1], at = hash(chat) % 5 + 1 }
		given[key] = variant
	end
	return variant
end

function M.Orb(props: Props): Node
	local variant = props.variant
	return Figure.Figure {
		shader = SHADERS[variant.family],
		loop = LOOPS[variant.family][variant.at],
		which = variant.at - 1,
		ink = props.ink or "$zeron.status.working",
		size = props.size or 16,
		held = props.held,
		class = `orb orb-{variant.family}-{variant.at}`,
	}
end

return M
