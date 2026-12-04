// egui -> Direct3D 11 (WowHelper's painter): positions in points, one texture, vertex colours
// premultiplied in gamma space by the painter. Compiled by build.rs into OUT_DIR/*.dxbc.
cbuffer CB : register(b0) { float2 screen; float2 pad; };
struct VIn { float2 pos : POSITION; float2 uv : TEXCOORD; float4 col : COLOR; };
struct VOut { float4 pos : SV_Position; float2 uv : TEXCOORD; float4 col : COLOR; };
VOut egui_vs(VIn i) {
    VOut o;
    o.pos = float4(2.0 * i.pos.x / screen.x - 1.0, 1.0 - 2.0 * i.pos.y / screen.y, 0.0, 1.0);
    o.uv = i.uv;
    o.col = i.col;
    return o;
}
Texture2D tex : register(t0);
SamplerState smp : register(s0);
float4 egui_ps(VOut i) : SV_Target { return i.col * tex.Sample(smp, i.uv); }
