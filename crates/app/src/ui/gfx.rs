//! egui -> Direct3D 11 (WowHelper's `ui/gfx.rs`, modelled on Mosaic's painter): premultiplied
//! gamma-space vertex colours blended into a UNORM back buffer; one dynamic vertex and index
//! buffer; two buffers FLIP_DISCARD. The two shaders are compiled by build.rs (Mosaic's way), so
//! nothing compiles when the window opens.

use std::collections::HashMap;

use windows::Win32::Foundation::{HMODULE, HWND, RECT};
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::{Interface, PCSTR, s};

const VS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/egui_vs.dxbc"));
const PS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/egui_ps.dxbc"));

struct Tex {
    _tex: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
}

pub struct Gfx {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    /// None once released (the device was lost).
    swap: Option<IDXGISwapChain1>,
    rtv: Option<ID3D11RenderTargetView>,
    pub width: u32,
    pub height: u32,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    layout: ID3D11InputLayout,
    cb: ID3D11Buffer,
    blend: ID3D11BlendState,
    raster: ID3D11RasterizerState,
    sampler: ID3D11SamplerState,
    vb: Option<(ID3D11Buffer, usize)>,
    ib: Option<(ID3D11Buffer, usize)>,
    textures: HashMap<egui::TextureId, Tex>,
}

impl Gfx {
    pub fn new(hwnd: HWND, width: u32, height: u32) -> windows::core::Result<Gfx> {
        unsafe {
            let mut device = None;
            let mut ctx = None;
            D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, Some(&[D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_0]), D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut ctx))?;
            let device: ID3D11Device = device.unwrap();
            let ctx = ctx.unwrap();
            let dxgi: IDXGIDevice = device.cast()?;
            let factory: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: width.max(1),
                Height: height.max(1),
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                ..Default::default()
            };
            let swap = factory.CreateSwapChainForHwnd(&device, hwnd, &desc, None, None)?;
            let mut vs = None;
            device.CreateVertexShader(VS, None, Some(&mut vs))?;
            let mut ps = None;
            device.CreatePixelShader(PS, None, Some(&mut ps))?;
            let el = |name: PCSTR, fmt, off| D3D11_INPUT_ELEMENT_DESC { SemanticName: name, SemanticIndex: 0, Format: fmt, InputSlot: 0, AlignedByteOffset: off, InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA, InstanceDataStepRate: 0 };
            let elems = [el(s!("POSITION"), DXGI_FORMAT_R32G32_FLOAT, 0), el(s!("TEXCOORD"), DXGI_FORMAT_R32G32_FLOAT, 8), el(s!("COLOR"), DXGI_FORMAT_R8G8B8A8_UNORM, 16)];
            let mut layout = None;
            device.CreateInputLayout(&elems, VS, Some(&mut layout))?;
            let mut cb = None;
            device.CreateBuffer(&D3D11_BUFFER_DESC { ByteWidth: 16, Usage: D3D11_USAGE_DYNAMIC, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32, ..Default::default() }, None, Some(&mut cb))?;
            let mut bd = D3D11_BLEND_DESC::default();
            bd.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_ONE,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_INV_DEST_ALPHA,
                DestBlendAlpha: D3D11_BLEND_ONE,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            let mut blend = None;
            device.CreateBlendState(&bd, Some(&mut blend))?;
            let mut raster = None;
            device.CreateRasterizerState(&D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_NONE, ScissorEnable: true.into(), ..Default::default() }, Some(&mut raster))?;
            let mut sampler = None;
            device.CreateSamplerState(&D3D11_SAMPLER_DESC { Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR, AddressU: D3D11_TEXTURE_ADDRESS_CLAMP, AddressV: D3D11_TEXTURE_ADDRESS_CLAMP, AddressW: D3D11_TEXTURE_ADDRESS_CLAMP, MaxLOD: f32::MAX, ..Default::default() }, Some(&mut sampler))?;
            let mut g = Gfx {
                device,
                ctx,
                swap: Some(swap),
                rtv: None,
                width,
                height,
                vs: vs.unwrap(),
                ps: ps.unwrap(),
                layout: layout.unwrap(),
                cb: cb.unwrap(),
                blend: blend.unwrap(),
                raster: raster.unwrap(),
                sampler: sampler.unwrap(),
                vb: None,
                ib: None,
                textures: HashMap::new(),
            };
            g.make_rtv()?;
            Ok(g)
        }
    }

    fn make_rtv(&mut self) -> windows::core::Result<()> {
        unsafe {
            let Some(swap) = &self.swap else { return Ok(()) };
            let back: ID3D11Texture2D = swap.GetBuffer(0)?;
            let mut rtv = None;
            self.device.CreateRenderTargetView(&back, None, Some(&mut rtv))?;
            self.rtv = rtv;
        }
        Ok(())
    }

    pub fn resize(&mut self, w: u32, h: u32) {
        if w == 0 || h == 0 || (w == self.width && h == self.height) {
            return;
        }
        self.rtv = None;
        unsafe {
            self.ctx.OMSetRenderTargets(None, None);
            if let Some(swap) = &self.swap {
                let _ = swap.ResizeBuffers(0, w, h, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0));
            }
        }
        self.width = w;
        self.height = h;
        let _ = self.make_rtv();
    }

    pub fn update_textures(&mut self, delta: &egui::TexturesDelta) {
        for (id, d) in delta.set.iter().flat_map(|(id, ds)| ds.iter().map(move |d| (id, d))) {
            let egui::ImageData::Color(img) = &d.image;
            let (w, h) = (img.size[0] as u32, img.size[1] as u32);
            let px: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
            unsafe {
                if let (Some(pos), Some(t)) = (d.pos, self.textures.get(id)) {
                    let b = D3D11_BOX { left: pos[0] as u32, top: pos[1] as u32, front: 0, right: pos[0] as u32 + w, bottom: pos[1] as u32 + h, back: 1 };
                    let res: ID3D11Resource = t._tex.cast().unwrap();
                    self.ctx.UpdateSubresource(&res, 0, Some(&b), px.as_ptr() as _, w * 4, 0);
                    continue;
                }
                let desc = D3D11_TEXTURE2D_DESC { Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_R8G8B8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32, ..Default::default() };
                let init = D3D11_SUBRESOURCE_DATA { pSysMem: px.as_ptr() as _, SysMemPitch: w * 4, SysMemSlicePitch: 0 };
                let mut tex = None;
                if self.device.CreateTexture2D(&desc, Some(&init), Some(&mut tex)).is_err() {
                    continue;
                }
                let tex = tex.unwrap();
                let mut srv = None;
                if self.device.CreateShaderResourceView(&tex, None, Some(&mut srv)).is_ok() {
                    self.textures.insert(*id, Tex { _tex: tex, srv: srv.unwrap() });
                }
            }
        }
    }

    pub fn free_textures(&mut self, delta: &egui::TexturesDelta) {
        for id in &delta.free {
            self.textures.remove(id);
        }
    }

    fn buffer(&self, size: usize, bind: D3D11_BIND_FLAG) -> Option<ID3D11Buffer> {
        let mut b = None;
        unsafe {
            self.device.CreateBuffer(&D3D11_BUFFER_DESC { ByteWidth: size as u32, Usage: D3D11_USAGE_DYNAMIC, BindFlags: bind.0 as u32, CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32, ..Default::default() }, None, Some(&mut b)).ok()?;
        }
        b
    }

    /// Let go of the window, so another swap chain can be made for it.
    pub fn release_swap(&mut self) {
        self.rtv = None;
        self.swap = None;
        unsafe {
            self.ctx.OMSetRenderTargets(None, None);
            self.ctx.ClearState();
            self.ctx.Flush();
        }
    }

    /// Draw and present; false when the GPU device is gone (the caller makes a new `Gfx`). `wait`: false while the window is being moved or sized; then a frame
    /// the swap chain can't take at once is dropped instead of blocking (the move loop runs on
    /// this thread: a blocking Present held each step of the drag for two frames).
    pub fn paint(&mut self, prims: &[egui::ClippedPrimitive], ppp: f32, clear: [f32; 4], wait: bool) -> bool {
        let alive = |d: &ID3D11Device| unsafe { d.GetDeviceRemovedReason() }.is_ok();
        let (Some(rtv), Some(swap)) = (self.rtv.clone(), self.swap.clone()) else { return self.swap.is_some() && alive(&self.device) };
        let (mut vn, mut inn) = (0usize, 0usize);
        for p in prims {
            if let egui::epaint::Primitive::Mesh(m) = &p.primitive {
                vn += m.vertices.len();
                inn += m.indices.len();
            }
        }
        let vbytes = vn.max(1) * 20;
        let ibytes = inn.max(1) * 4;
        if self.vb.as_ref().is_none_or(|(_, c)| *c < vbytes) {
            let c = (vbytes * 3 / 2).max(1 << 16);
            self.vb = self.buffer(c, D3D11_BIND_VERTEX_BUFFER).map(|b| (b, c));
        }
        if self.ib.as_ref().is_none_or(|(_, c)| *c < ibytes) {
            let c = (ibytes * 3 / 2).max(1 << 16);
            self.ib = self.buffer(c, D3D11_BIND_INDEX_BUFFER).map(|b| (b, c));
        }
        let (Some(vb), Some(ib)) = (self.vb.as_ref().map(|b| b.0.clone()), self.ib.as_ref().map(|b| b.0.clone())) else { return alive(&self.device) };
        unsafe {
            let mut mv = D3D11_MAPPED_SUBRESOURCE::default();
            let mut mi = D3D11_MAPPED_SUBRESOURCE::default();
            if self.ctx.Map(&vb, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mv)).is_err() || self.ctx.Map(&ib, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mi)).is_err() {
                return alive(&self.device);
            }
            let mut vo = mv.pData as *mut u8;
            let mut io = mi.pData as *mut u32;
            for p in prims {
                if let egui::epaint::Primitive::Mesh(m) = &p.primitive {
                    let n = m.vertices.len() * 20;
                    std::ptr::copy_nonoverlapping(m.vertices.as_ptr() as *const u8, vo, n);
                    vo = vo.add(n);
                    std::ptr::copy_nonoverlapping(m.indices.as_ptr(), io, m.indices.len());
                    io = io.add(m.indices.len());
                }
            }
            self.ctx.Unmap(&vb, 0);
            self.ctx.Unmap(&ib, 0);

            let mut mc = D3D11_MAPPED_SUBRESOURCE::default();
            if self.ctx.Map(&self.cb, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mc)).is_ok() {
                let v = [self.width as f32 / ppp, self.height as f32 / ppp, 0.0, 0.0];
                std::ptr::copy_nonoverlapping(v.as_ptr() as *const u8, mc.pData as *mut u8, 16);
                self.ctx.Unmap(&self.cb, 0);
            }
            self.ctx.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
            self.ctx.ClearRenderTargetView(&rtv, &clear);
            let vp = D3D11_VIEWPORT { Width: self.width as f32, Height: self.height as f32, MaxDepth: 1.0, ..Default::default() };
            self.ctx.RSSetViewports(Some(&[vp]));
            self.ctx.RSSetState(&self.raster);
            self.ctx.OMSetBlendState(&self.blend, None, 0xffff_ffff);
            self.ctx.IASetInputLayout(&self.layout);
            self.ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.ctx.IASetVertexBuffers(0, 1, Some(&Some(vb)), Some(&20), Some(&0));
            self.ctx.IASetIndexBuffer(&ib, DXGI_FORMAT_R32_UINT, 0);
            self.ctx.VSSetShader(&self.vs, None);
            self.ctx.PSSetShader(&self.ps, None);
            self.ctx.VSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
            self.ctx.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            let (mut vbase, mut ibase) = (0i32, 0u32);
            for p in prims {
                let egui::epaint::Primitive::Mesh(m) = &p.primitive else { continue };
                let c = p.clip_rect;
                let r = RECT { left: (c.min.x * ppp).round().max(0.0) as i32, top: (c.min.y * ppp).round().max(0.0) as i32, right: (c.max.x * ppp).round().min(self.width as f32) as i32, bottom: (c.max.y * ppp).round().min(self.height as f32) as i32 };
                if r.right > r.left && r.bottom > r.top && !m.indices.is_empty()
                    && let Some(t) = self.textures.get(&m.texture_id)
                {
                    self.ctx.RSSetScissorRects(Some(&[r]));
                    self.ctx.PSSetShaderResources(0, Some(&[Some(t.srv.clone())]));
                    self.ctx.DrawIndexed(m.indices.len() as u32, ibase, vbase);
                }
                vbase += m.vertices.len() as i32;
                ibase += m.indices.len() as u32;
            }
            let hr = swap.Present(1, if wait { DXGI_PRESENT(0) } else { DXGI_PRESENT_DO_NOT_WAIT });
            !matches!(hr, DXGI_ERROR_DEVICE_REMOVED | DXGI_ERROR_DEVICE_RESET)
        }
    }
}
