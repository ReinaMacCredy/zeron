local Figure = require("@self/figure")

-- What an agent is at, as four blocks in outline: a cube turning while it thinks, keys while it edits, and so on.
-- Shapes and timings: AICSS Activity Indicators (MIT, THIRD_PARTY_NOTICES.md), each cut to a run that comes back to its start.
local M = {}

export type Name = "thinking" | "writing" | "planning" | "searching" | "summarizing" | "analyzing" | "building" | "generating"

-- (Twenty frames a second: a sheet of forty to sixty, drawn as the scene comes up.)
local ORDER: { Name } = { "thinking", "writing", "planning", "searching", "summarizing", "analyzing", "building", "generating" }
local LOOPS: { [Name]: Figure.Loop } = {
	thinking = { cycle = 3.4, frames = 68, fps = 20, still = { { 0.44, 0.85 }, { 1.29, 1.7 }, { 2.14, 2.55 }, { 2.99, 3.4 } } },
	writing = { cycle = 2.7, frames = 54, fps = 20, still = { { 1.01, 1.23 }, { 2.41, 2.7 } } },
	planning = { cycle = 3.6, frames = 72, fps = 20, still = { { 0, 0.3 }, { 1.16, 1.3 }, { 2.14, 2.5 }, { 3.55, 3.6 } }, rest = 2.3 },
	searching = { cycle = 3.8, frames = 76, fps = 20, still = { { 0.66, 1.15 }, { 1.52, 1.9 }, { 2.56, 3.05 }, { 3.42, 3.8 } }, rest = 0.9 },
	summarizing = { cycle = 2.6, frames = 52, fps = 20, still = { { 0, 0.15 }, { 0.8, 0.9 }, { 1.35, 2 }, { 2.45, 2.6 } } },
	analyzing = { cycle = 3.12, frames = 62, fps = 62 / 3.12, still = { { 0.38, 0.52 }, { 0.9, 1.04 }, { 1.42, 1.56 }, { 1.94, 2.08 }, { 2.46, 2.6 }, { 2.98, 3.12 } } },
	building = { cycle = 3.28, frames = 66, fps = 66 / 3.28, still = { { 0.52, 0.82 }, { 1.34, 1.64 }, { 2.16, 2.46 }, { 2.98, 3.28 } } },
	generating = { cycle = 2.2, frames = 44, fps = 20, still = { { 0.96, 1.75 }, { 2.1, 2.2 } }, rest = 1.2 },
}

local BLOCKS = ui.shader([[
fn zr_out(t:f32)->f32 { let u=1.-clamp(t,0.,1.); return 1.-u*u*u; }
fn zr_io(t:f32)->f32 { let u=clamp(t,0.,1.); return select(1.-pow(2.-2.*u,3.)/2.,4.*u*u*u,u<.5); }
// Isometric: a point of the blocks' space on the drawing's plane, y down.
fn zr_at(p:vec3<f32>)->vec2<f32> { return vec2((p.x-p.y)*17.32,(p.x+p.y)*10.-p.z*20.); }
// One face laid over what is there: opaque (lit by `lit`), its edges in a hairline. look: line's strength, its
// half width, pixels to a unit.
fn zr_face(a:f32,q:vec2<f32>,c:array<vec2<f32>,4>,lit:f32,look:vec3<f32>)->f32 {
 var c4=c;
 var near=1e6; var inside=1e6;
 let turn=sign((c4[1].x-c4[0].x)*(c4[2].y-c4[1].y)-(c4[1].y-c4[0].y)*(c4[2].x-c4[1].x));
 for (var i=0;i<4;i++) {
  let o=c4[i]; let e=c4[(i+1)%4]-o; let d=q-o;
  let l=max(dot(e,e),1e-6);
  near=min(near,length(d-e*clamp(dot(d,e)/l,0.,1.)));
  inside=min(inside,turn*(e.x*d.y-e.y*d.x)/sqrt(l));
 }
 let body=mix(a,lit,clamp(inside*look.z+.5,0.,1.)*abs(turn));
 return mix(body,look.x,clamp((look.y-near)*look.z+.5,0.,1.));
}
fn zr_box(a:f32,q:vec2<f32>,o:vec3<f32>,d:vec3<f32>,lit:f32,look:vec3<f32>)->f32 {
 let e=o+d;
 let l=vec3(mix(look.x,1.,lit),look.yz);
 let t0=zr_at(vec3(o.x,e.y,e.z)); let t1=zr_at(e); let t2=zr_at(vec3(e.x,o.y,e.z)); let low=zr_at(vec3(e.xy,o.z));
 var r=zr_face(a,q,array(zr_at(vec3(o.x,e.y,o.z)),low,t1,t0),0.,l);
 r=zr_face(r,q,array(zr_at(vec3(e.x,o.yz)),low,t1,t2),0.,l);
 return zr_face(r,q,array(zr_at(vec3(o.xy,e.z)),t2,t1,t0),lit,l);
}
fn zr_turned(v:vec3<f32>,axis:i32,c:f32,s:f32)->vec3<f32> {
 if axis==0 { return vec3(v.x,v.y*c-v.z*s,v.y*s+v.z*c); }
 if axis==1 { return vec3(v.x*c+v.z*s,v.y,v.z*c-v.x*s); }
 return vec3(v.x*c-v.y*s,v.x*s+v.y*c,v.z);
}
// A cube of eight, a layer turned a quarter at a time.
fn zr_cube(q:vec2<f32>,T:f32,look:vec3<f32>)->f32 {
 var moves=array<vec3<i32>,4>(vec3(0,0,-1),vec3(1,1,-1),vec3(0,0,1),vec3(2,0,1));
 let m=moves[i32(T/.85)%4];
 let g=f32(m.z)*zr_io((T%.85)/.44)*1.5707963;
 let c=cos(g); let s=sin(g);
 var a=0.;
 for (var side=0;side<2;side++) {
  let moving=side==m.y;
  var used=array<bool,4>(false,false,false,false);
  for (var n=0;n<4;n++) {
   var at=0; var least=1e6; var o=vec3(0.);
   for (var i=0;i<4;i++) {
    if used[i] { continue; }
    var v=vec3(0.);
    v[m.x]=f32(side)-.5; v[(m.x+1)%3]=f32(i/2)-.5; v[(m.x+2)%3]=f32(i%2)-.5;
    let r=select(v,zr_turned(v,m.x,c,s),moving);
    let deep=r.x+r.y+r.z;
    if deep<least-1e-4 { least=deep; at=i; o=v; }
   }
   used[at]=true;
   for (var f=0;f<6;f++) {
    var nrm=vec3(0.);
    nrm[f/2]=select(-1.,1.,f%2==0);
    let faced=select(nrm,zr_turned(nrm,m.x,c,s),moving);
    if faced.x+faced.y+faced.z<=1e-4 { continue; }
    var face=array<vec2<f32>,4>();
    for (var k=0;k<4;k++) {
     var p=nrm*.5;
     p[(f/2+1)%3]=select(-.5,.5,k==1||k==2); p[(f/2+2)%3]=select(-.5,.5,k>1);
     let w=o+p;
     face[k]=zr_at(select(w,zr_turned(w,m.x,c,s),moving)+vec3(1.,1.,0.));
    }
    a=zr_face(a,q,face,0.,look);
   }
  }
 }
 return a;
}
// A span of a run, eased: 0 before `at`, 1 once `long` has passed.
fn zr_seg(t:f32,at:f32,long:f32)->f32 { return zr_io((t-at)/long); }
fn fill(input:FillInput)->vec4<f32> {
 let ink=input.params[0];
 let v=i32(input.params[1].x+.5);
 let T=input.time;
 // Each scene's middle and half its room, as its source measures them; some keep to the middle of what they draw.
 var room=array<vec2<f32>,8>(vec2(20.,51.245),vec2(20.7,41.836),vec2(11.5,41.836),vec2(18.,50.496),vec2(17.4,41.836),vec2(16.25,41.836),vec2(13.,41.836),vec2(19.,41.836));
 let k=min(input.size.x,input.size.y)*.5/room[v].y;
 let look=vec3(.55,.375/k,k*input.scale);
 var q=(input.p-input.size*.5)/k+vec2(0.,room[v].x);
 let raw=(input.p-input.size*.5)/k;
 var a=0.;
 if v==0 { return vec4(ink.rgb,ink.a*zr_cube(q,T,look)); }
 // Where each block stands: its corner, its size, how far it is pressed.
 var at=array<vec3<f32>,4>(vec3(0.),vec3(1.3,0.,0.),vec3(0.,1.3,0.),vec3(1.3,1.3,0.));
 var size=array<vec3<f32>,4>(vec3(1.),vec3(1.),vec3(1.),vec3(1.));
 var lit=array<f32,4>(0.,0.,0.,0.);
 if v==1 {
  // Key, when, how long.
  var keys=array<vec3<f32>,11>(vec3(0.,0.,0.109),vec3(3.,0.16,0.099),vec3(2.,0.337,0.108),vec3(3.,0.472,0.089),vec3(0.,0.676,0.089),vec3(3.,1.23,0.067),vec3(1.,1.426,0.064),vec3(2.,1.622,0.077),vec3(1.,1.744,0.071),vec3(2.,1.88,0.092),vec3(3.,2.059,0.109));
  for (var i=0;i<11;i++) {
   let on=T-keys[i].y;
   if on<0. { continue; }
   let down=zr_out(on/.055)*(1.-zr_out((on-.055-keys[i].z)/.19));
   let key=i32(keys[i].x);
   lit[key]=max(lit[key],down);
  }
  for (var i=0;i<4;i++) { size[i].z=.34-.22*lit[i]; lit[i]=.15*lit[i]; }
 } else if v==2 {
  var turns=array<f32,4>(0.,1.,3.,2.);
  for (var i=0;i<4;i++) {
   let n=turns[i];
   let here=select(zr_seg(T,n*.3,.26)-zr_seg(T,2.95+n*.12,.24),1.,i==0);
   let rise=zr_seg(T,1.3+n*.18,.3)-zr_seg(T,2.5+n*.12,.25);
   let wide=mix(.2,1.,here);
   at[i]=at[i]+vec3(vec2((1.-wide)*.5),0.);
   size[i]=select(vec3(wide,wide,mix(.5,1.,rise)*here),vec3(0.),here<=.01);
  }
 } else if v==3 {
  // The two blocks a round pushes aside, each along x or y.
  var rounds=array<vec4<i32>,2>(vec4(2,1,1,1),vec4(1,0,3,1));
  let r=rounds[i32(T/1.9)%2]; let t=T%1.9;
  let first=.5*(zr_seg(t,0.,.3)-zr_seg(t,1.15,.27)); let second=.5*(zr_seg(t,.36,.3)-zr_seg(t,1.25,.27));
  for (var i=0;i<4;i++) {
   size[i].z=.5;
   let way=vec2(select(-1.,1.,i%2==1),select(-1.,1.,i>1));
   var push=vec2(0.);
   if i==r.x { push=way*first*select(vec2(1.,0.),vec2(0.,1.),r.y==1); }
   if i==r.z { push=way*second*select(vec2(1.,0.),vec2(0.,1.),r.w==1); }
   at[i]=at[i]+vec3(push,0.);
  }
 } else if v==4 {
  let turn=zr_seg(T,.15,.65)*1.5707963;
  let shut=zr_seg(T,.9,.45)-zr_seg(T,2.,.45);
  let step=mix(1.3,1.,shut); let tall=mix(.62,.5,shut);
  let c=cos(turn); let s=sin(turn);
  q=raw+zr_at(vec3(1.15,1.15,tall*.5));
  var used=array<bool,4>(false,false,false,false);
  for (var n=0;n<4;n++) {
   var pick=0; var least=1e6; var m=vec2(0.);
   for (var i=0;i<4;i++) {
    if used[i] { continue; }
    let o=step*(vec2(f32(i%2),f32(i/2))-.5);
    let deep=o.x*(c+s)+o.y*(c-s);
    if deep<least-1e-4 { least=deep; pick=i; m=o; }
   }
   used[pick]=true;
   var base=array<vec2<f32>,4>();
   for (var i=0;i<4;i++) {
    let p=m+vec2(select(-.5,.5,i==1||i==2),select(-.5,.5,i>1));
    base[i]=vec2(1.15)+vec2(p.x*c-p.y*s,p.x*s+p.y*c);
   }
   for (var i=0;i<4;i++) {
    let o=base[i]; let e=base[(i+1)%4];
    if (e.y-o.y)-(e.x-o.x)<=1e-4 { continue; }
    a=zr_face(a,q,array(zr_at(vec3(o,0.)),zr_at(vec3(e,0.)),zr_at(vec3(e,tall)),zr_at(vec3(o,tall))),0.,look);
   }
   a=zr_face(a,q,array(zr_at(vec3(base[0],tall)),zr_at(vec3(base[1],tall)),zr_at(vec3(base[2],tall)),zr_at(vec3(base[3],tall))),0.,look);
  }
  return vec4(ink.rgb,ink.a*a);
 } else if v==5 {
  var states=array<vec4<f32>,6>(vec4(0.4,0.5,0.9,0.6),vec4(0.95,0.95,0.9,0.6),vec4(0.4,0.95,0.9,0.6),vec4(0.4,0.95,0.9,0.35),vec4(0.95,0.95,0.5,0.35),vec4(0.4,0.95,0.9,0.35));
  let n=i32(T/.52+1e-3);
  let h=mix(states[n%6],states[(n+1)%6],zr_io((T-f32(n)*.52)/.38));
  for (var i=0;i<4;i++) { size[i].z=h[i]; }
 } else if v==6 {
  // Three blocks and a gap that goes round: the one behind it slides in.
  var ring=array<vec2<f32>,4>(vec2(0.,0.),vec2(1.3,0.),vec2(1.3,1.3),vec2(0.,1.3));
  let n=i32(T/.82+1e-3);
  let gap=(4-n%4)%4;
  size[3]=vec3(0.);
  var put=0;
  for (var i=0;i<4;i++) {
   if i==gap { continue; }
   let o=select(ring[i],mix(ring[i],ring[gap],zr_io((T-f32(n)*.82)/.52)),i==(gap+3)%4);
   at[put]=vec3(o,0.);
   put+=1;
  }
  for (var i=0;i<2;i++) { for (var j=0;j<2-i;j++) {
   if at[j].x+at[j].y>at[j+1].x+at[j+1].y { let o=at[j]; at[j]=at[j+1]; at[j+1]=o; }
  } }
 } else {
  var turns=array<f32,4>(3.,0.,1.,2.);
  var tops=array<f32,4>(0.8,0.6,0.65,0.7);
  let back=1.-zr_out((T-1.75)/.35);
  var sum=0.;
  for (var i=0;i<4;i++) {
   size[i].z=tops[i]*zr_out((T-turns[i]*.22)/.3)*back;
   sum+=size[i].z;
  }
  q=raw+vec2(0.,mix(23.,15.,mix(.5,sum/2.75,.4)));
 }
 if v==5||v==6 {
  var low=vec2(1e6); var high=vec2(-1e6);
  for (var i=0;i<4;i++) {
   if size[i].x<=0. { continue; }
   let o=at[i]; let e=o+size[i];
   low=min(low,vec2(zr_at(vec3(o.x,e.y,0.)).x,zr_at(vec3(o.xy,e.z)).y));
   high=max(high,vec2(zr_at(vec3(e.x,o.y,0.)).x,zr_at(vec3(e.xy,0.)).y));
  }
  q=raw+(low+high)*.5;
 }
 for (var i=0;i<4;i++) {
  if size[i].x>0. { a=zr_box(a,q,at[i],size[i],lit[i],look); }
 }
 return vec4(ink.rgb,ink.a*a);
}
]])

function M.Scene(props: { name: Name, size: number?, ink: string? }): Node
	return Figure.Figure {
		shader = BLOCKS,
		loop = LOOPS[props.name],
		which = (table.find(ORDER, props.name) or 1) - 1,
		ink = props.ink or "$text.primary",
		size = props.size or 22,
		class = `scene scene-{props.name}`,
	}
end

return M
