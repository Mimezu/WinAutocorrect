-- Run from the addon folder: lua5.1 tests/addon.lua
-- The addon against a small mock of the WoW API: pixel layout, repainting only changed cells,
-- hooks, the 50 ms poll, focus classification, the Autocorrect Forever bit, /wal and /wal test.
local root = string.match(arg[0], "^(.*)[/\\]tests[/\\]") or "."
local function eq(actual, expected, label)
    assert(actual == expected, (label or "value") .. ": got " .. tostring(actual) .. ", wanted " .. tostring(expected))
end
local function near(actual, expected, label)
    assert(math.abs(actual - expected) < 1e-9, (label or "value") .. ": " .. tostring(actual) .. " ~= " .. tostring(expected))
end

-- The mock.
local physical = { 1920, 1080 }
local focus, paints, said = nil, 0, {}
local function Texture(parent)
    local t = { parent = parent, shown = true }
    function t:SetColorTexture(r, g, b, a) paints = paints + 1; self.color = { r, g, b, a } end
    function t:SetSize(w, h) self.w, self.h = w, h end
    function t:SetPoint(point, rel, relPoint, x, y) self.point = { point, rel, relPoint, x, y } end
    function t:SetAllPoints() end
    function t:ClearAllPoints() self.point = nil end
    function t:SetSnapToPixelGrid(v) self.snap = v end
    function t:SetTexelSnappingBias(v) self.bias = v end
    function t:Hide() self.shown = false end
    return t
end
local frames = {}
local function Frame(kind, name, parent)
    local f = { kind = kind, name = name, parent = parent, scripts = {}, hooks = {}, events = {}, textures = {}, shown = true, scale = 1 }
    function f:GetName() return self.name end
    function f:GetParent() return self.parent end
    function f:GetObjectType() return self.kind end
    function f:SetFrameStrata(s) self.strata = s end
    function f:SetFrameLevel(l) self.level = l end
    function f:EnableMouse(on) self.mouse = on end
    function f:SetScale(s) self.scale = s end
    function f:SetIgnoreParentScale(v) self.ignoreParentScale = v end
    function f:GetEffectiveScale()
        if self.ignoreParentScale or not self.parent then return self.scale end
        return self.scale * self.parent:GetEffectiveScale()
    end
    function f:SetPoint(point, rel, relPoint, x, y) self.point = { point, rel, relPoint, x, y } end
    function f:ClearAllPoints() self.point = nil end
    function f:SetSize(w, h) self.w, self.h = w, h end
    function f:CreateTexture() local t = Texture(self); self.textures[#self.textures + 1] = t; return t end
    function f:SetScript(kind, fn) self.scripts[kind] = fn end
    function f:HookScript(kind, fn) self.hooks[kind] = self.hooks[kind] or {}; table.insert(self.hooks[kind], fn) end
    function f:RegisterEvent(e) self.events[e] = true end
    function f:Show() self.shown = true end
    function f:Hide() self.shown = false end
    function f:SetShown(v) self.shown = v end
    function f:IsShown() return self.shown end
    function f:Fire(kind, ...) for _, fn in ipairs(self.hooks[kind] or {}) do fn(self, ...) end end
    function f:Event(...) self.scripts.OnEvent(self, ...) end
    frames[#frames + 1] = f
    if name then _G[name] = f end
    return f
end
local function EditBox(name, parent, text, cursor)
    local b = Frame("EditBox", name, parent)
    b.text, b.cursor = text or "", cursor
    function b:GetText() return self.text end
    function b:GetCursorPosition() return self.cursor or #self.text end
    function b:IsNumeric() return self.numeric == true end
    function b:IsMultiLine() return self.multiLine == true end
    function b:SetText() error("the addon must never set a box's text") end
    function b:Insert() error("the addon must never insert text") end
    function b:SetFocus() error("the addon must never move the focus") end
    return b
end
UIParent = Frame("Frame", "UIParent")
UIParent.scale = 768 / 1080 * 1.0   -- the game's UIParent at uiScale 1 on a 1080 screen
function CreateFrame(kind, name, parent) return Frame(kind, name, parent) end
function GetPhysicalScreenSize() return physical[1], physical[2] end
function GetCurrentKeyBoardFocus() return focus end
local secureHooks = {}
function hooksecurefunc(a, b, c)
    if type(a) == "table" then secureHooks[b] = c else secureHooks[a] = b end
end
local activeChat
ChatFrameUtil = { GetActiveWindow = function() return activeChat end, ActivateChat = function() end }
NUM_CHAT_WINDOWS = 2
local chat1, chat2 = EditBox("ChatFrame1EditBox", UIParent), EditBox("ChatFrame2EditBox", UIParent)
local acfLoaded = false
C_AddOns = { IsAddOnLoaded = function(name) return name == "AutocorrectForever" and acfLoaded end }
SlashCmdList = {}
function print(...) said[#said + 1] = table.concat({ ... }, " ") end

dofile(root .. "/Encoder.lua")
dofile(root .. "/WinAutocorrectLink.lua")
local L = WinAutocorrectLink
local strip = WinAutocorrectLinkFrame
assert(strip, "the strip frame exists")
local function cells() local out = {}; for i, t in ipairs(strip.textures) do out[i] = t.color[1] + t.color[2] * 2 + t.color[3] * 4 end; return out end
local function expect(f, text, atEnd, acf, label)
    eq(table.concat(cells(), ""), table.concat(L.Cells(L.Payload(f, text, atEnd, acf)), ""), label)
end

-- Layout: 2 x 2 physical pixels a cell from the top-left corner, at any UI scale.
eq(strip.parent, UIParent, "parented to UIParent")
eq(strip.strata, "TOOLTIP", "tooltip strata")
eq(strip.mouse, false, "mouse disabled")
eq(strip.point[1], "TOPLEFT", "anchored top-left"); eq(strip.point[2], UIParent, "to UIParent"); eq(strip.point[3], "TOPLEFT")
eq(strip.point[4], 0); eq(strip.point[5], 0)
local unit = 768 / 1080 * 2
near(strip.w, unit * 11, "frame width 22 px"); near(strip.h, unit, "frame height 2 px")
eq(#strip.textures, 11, "eleven textures")
for i, t in ipairs(strip.textures) do
    near(t.w, unit, "cell width"); near(t.h, unit, "cell height")
    eq(t.point[1], "TOPLEFT"); near(t.point[4], (i - 1) * unit, "cell x"); eq(t.point[5], 0, "cell y")
    eq(t.snap, false, "no pixel snapping"); eq(t.bias, 0, "no texel bias")
end
assert(strip.events.DISPLAY_SIZE_CHANGED and strip.events.UI_SCALE_CHANGED and strip.events.PLAYER_LOGIN, "events")

-- At load: no box, every cell painted once.
eq(paints, 11, "each cell painted once at load")
expect(0, "", false, false, "no focus at load")
eq(table.concat(cells(), "", 1, 3), "563", "header magenta cyan yellow")
assert(chat1.hooks.OnTextChanged and chat1.hooks.OnEditFocusGained and chat1.hooks.OnEditFocusLost and chat1.hooks.OnCursorChanged, "chat 1 hooked")
assert(chat2.hooks.OnTextChanged, "chat 2 hooked")
assert(secureHooks.ActivateChat, "ChatFrameUtil.ActivateChat hooked")

-- Typing in chat: only the changed cells repaint.
focus = chat1
chat1.text = "hello teh"
chat1:Fire("OnEditFocusGained")
chat1:Fire("OnTextChanged", true)
expect(1, "hello teh", true, false, "chat box with text")
local before = L.Cells(L.Payload(1, "hello teh", true, false))
chat1.text = "hello teh "
paints = 0
chat1:Fire("OnTextChanged", true)
expect(1, "hello teh ", true, false, "after a space")
local after, changed = L.Cells(L.Payload(1, "hello teh ", true, false)), 0
for i = 1, 11 do if before[i] ~= after[i] then changed = changed + 1 end end
eq(paints, changed, "only changed cells repainted")
paints = 0
chat1:Fire("OnCursorChanged")
eq(paints, 0, "nothing repainted when nothing changed")
chat1.cursor = 3
chat1:Fire("OnCursorChanged")
expect(1, "hello teh ", false, false, "cursor not at end")
chat1.cursor = nil
chat1.text = "/dance"
chat1:Fire("OnTextChanged", true)
expect(1, "/dance", true, false, "a command line")

-- Focus lost: the box is still what the API returns during OnEditFocusLost.
chat1:Fire("OnEditFocusLost")
expect(0, "", false, false, "focus lost")
focus = nil

-- Autocorrect Forever loaded and enabled: bit 4.
acfLoaded = true
AutocorrectForeverDB = { enabled = true }
strip:Event("PLAYER_LOGIN")
expect(0, "", false, true, "acf on")
AutocorrectForeverDB.enabled = false
strip:Event("ADDON_LOADED", "AutocorrectForever")
expect(0, "", false, false, "acf switched off")
acfLoaded = false
strip:Event("PLAYER_LOGIN")
expect(0, "", false, false, "acf not loaded")

-- The poll: a box the hooks have never seen, found within 50 ms and hooked then.
local mail = EditBox("SendMailBodyEditBox", UIParent, "Dear friend", nil)
mail.multiLine = true
focus = mail
strip.scripts.OnUpdate(strip, 0.02)
expect(0, "", false, false, "nothing before 50 ms")
strip.scripts.OnUpdate(strip, 0.04)
expect(2, "Dear friend", true, false, "mail body is plain text")
assert(mail.hooks.OnTextChanged, "the polled box is hooked")
mail.text = "Dear friend, teh"
mail:Fire("OnTextChanged", true)
expect(2, "Dear friend, teh", true, false, "mail body typing")
focus = nil
strip.scripts.OnUpdate(strip, 0.06)
expect(0, "", false, false, "focus gone without an event")

-- Classification.
local function kind(box)
    focus = box
    strip.scripts.OnUpdate(strip, 0.1)
    local c = cells()
    focus = nil
    strip.scripts.OnUpdate(strip, 0.1)
    return c[4] % 4
end
eq(kind(EditBox("MacroFrameText", UIParent, "/cast Fireball")), 3, "macro editor is code")
local macro = EditBox("MacroFrameText", UIParent, "x"); macro.multiLine = true
eq(kind(macro), 3, "a multiline macro editor is still code")
eq(kind(EditBox("AuctionatorSearchBox", UIParent, "linen")), 3, "a search box is code")
eq(kind(EditBox("BagnonSearchFrameEditBox", UIParent, "x")), 3, "search anywhere in the name")
local amount = EditBox("MoneyInputFrameGold", UIParent, "12"); amount.numeric = true
eq(kind(amount), 3, "a numeric box is code")
eq(kind(EditBox("GuildMemberNoteEditBox", UIParent, "likes fishing")), 2, "a guild note is plain")
eq(kind(EditBox("GuildMemberOfficerNoteEditBox", UIParent, "x")), 2, "an officer note is plain")
eq(kind(EditBox("ArchiveLetterEditBox", UIParent, "x")), 2, "a letter is plain")
local popup = Frame("Frame", "StaticPopup1", UIParent)
popup.which = "SET_FRIENDNOTE"
eq(kind(EditBox("StaticPopup1EditBox", popup, "my friend")), 2, "a friend note popup is plain")
popup.which = "SET_GUILDOFFICERNOTE"
eq(kind(EditBox("StaticPopup1EditBox", popup, "x")), 2, "an officer note popup is plain")
popup.which = "ADD_FRIEND"
eq(kind(EditBox("StaticPopup1EditBox", popup, "Orvanith")), 3, "a name popup is code")
popup.which = nil
eq(kind(EditBox("StaticPopup1EditBox", popup, "x")), 3, "a popup of unknown kind is code")
local anon = EditBox(nil, Frame("Frame", "SomeAddonFrame", UIParent), "x"); anon.multiLine = true
eq(kind(anon), 2, "an unnamed multiline box is plain")
eq(kind(EditBox(nil, Frame("Frame", "SomeAddonFrame", UIParent), "x")), 3, "an unnamed single-line box is code")
eq(kind(EditBox(nil, Frame("Frame", "GuildMemberNoteFrame", UIParent), "x")), 2, "named through its parent")
local whisper = EditBox(nil, UIParent, "x"); whisper.chatFrame = {}
eq(kind(whisper), 1, "a box with .chatFrame is chat")
local im = EditBox("SomeIMEditBox", UIParent, "x")
activeChat = im
eq(kind(im), 1, "the active chat window is chat")
activeChat = nil
eq(kind(chat2), 1, "ChatFrame2EditBox is chat")
local odd = Frame("Button", "NotABox", UIParent)
eq(kind(odd), 0, "a focused non-edit-box counts as no focus")

-- Chat activation hooks a new box through the secure hook.
local new = EditBox("NewWhisperEditBox", UIParent, "")
secureHooks.ActivateChat(new)
assert(new.hooks.OnTextChanged, "activated box hooked")

-- Scale changes: the cells follow the physical pixel.
physical = { 2560, 1440 }
strip:Event("DISPLAY_SIZE_CHANGED")
unit = 768 / 1440 * 2
near(strip.w, unit * 11, "width after resize"); near(strip.textures[6].point[4], 5 * unit, "cell x after resize")
strip.ignoreParentScale = nil   -- a client without SetIgnoreParentScale: the parent's scale counts
UIParent.scale = 0.5
strip:Event("UI_SCALE_CHANGED")
near(strip.w, (768 / 1440 / 0.5) * 2 * 11, "width follows the effective scale")
strip.ignoreParentScale = true

-- /wal and /wal test.
said = {}
focus = chat1
chat1.text = "hello teh"
chat1:Fire("OnTextChanged", true)
SlashCmdList.WINAUTOCORRECTLINK("")
assert(string.find(said[1], "focus chat, 9 characters, token hash " .. string.format("%03X", L.Fnv1a32("teh") % 4096), 1, true), said[1])
assert(string.find(said[1], "cursor at the end", 1, true), said[1])
assert(string.find(said[1], "code " .. L.Hex(L.Payload(1, "hello teh", true, false)), 1, true), said[1])
chat1:Fire("OnEditFocusLost"); focus = nil
said = {}
SlashCmdList.WINAUTOCORRECTLINK("")
assert(string.find(said[1], "focus none", 1, true), said[1])
assert(said[2] and string.find(said[2], "last box: chat, 9 characters", 1, true), tostring(said[2]))
said = {}
SlashCmdList.WINAUTOCORRECTLINK(" test ")
local view = WinAutocorrectLinkPreview
assert(view and view:IsShown(), "preview shown")
eq(#view.textures, 12, "backdrop and eleven cells")
for i = 1, 11 do
    local a, b = view.textures[i + 1].color, strip.textures[i].color
    eq(a[1] .. a[2] .. a[3], b[1] .. b[2] .. b[3], "preview cell " .. i .. " matches")
end
focus = chat1; chat1.text = "abc"; chat1:Fire("OnTextChanged", true)
for i = 1, 11 do
    local a, b = view.textures[i + 1].color, strip.textures[i].color
    eq(a[1] .. a[2] .. a[3], b[1] .. b[2] .. b[3], "preview follows cell " .. i)
end
SlashCmdList.WINAUTOCORRECTLINK("test")
assert(not view:IsShown(), "preview hidden again")
assert(string.find(said[2], "preview off", 1, true), said[2])
assert(strip:IsShown(), "the strip itself is never hidden")
assert(not L.problem, "no error was swallowed: " .. tostring(L.problem))
print = function(...) io.write(table.concat({ ... }, " "), "\n") end
print("PASS addon: layout, repaint, hooks, poll, classification, acf bit, scale changes, /wal, /wal test")
