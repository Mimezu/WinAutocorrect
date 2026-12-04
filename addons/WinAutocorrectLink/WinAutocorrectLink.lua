-- WinAutocorrect Link: tells the WinAutocorrect app, through 11 cells of 2x2 pixels at the top-left
-- corner of the screen, whether a text box has the keyboard and a check of its text (the app's
-- docs/WOW-LINK.md). Read-only: it never changes a box's text and calls nothing protected.
local L = WinAutocorrectLink
local CELL_PX, THROTTLE, PREVIEW_PX = 2, 0.05, 24
local KIND = { [0] = "none", "chat", "plain text", "code or search" }

local frame, textures, drawn = nil, {}, {}
local preview, previewTextures = nil, {}
local hooked, acfLoaded = {}, false
local state = { focus = 0, text = "", atEnd = false, acf = false }
local last                       -- the last state with a box, for /wal after Enter closed the chat
local elapsed, lastFocus = 0, nil

local function Say(text) print("WinAutocorrect Link: " .. text) end

local function IsAddOnLoaded(name)
    local f = (C_AddOns and C_AddOns.IsAddOnLoaded) or _G.IsAddOnLoaded
    return type(f) == "function" and f(name) and true or false
end

-- The box's name, or the nearest named frame's above it ("" when none).
local function NameOf(box)
    local f = box
    for _ = 1, 4 do
        if not f then break end
        local name = f.GetName and f:GetName()
        if name then return name end
        f = f.GetParent and f:GetParent()
    end
    return ""
end

-- Which kind of box has the keyboard: chat, plain text, or code or search (also when unsure).
local function Classify(box)
    local name = NameOf(box)
    if string.find(name, "^ChatFrame%d+EditBox$") or box.chatFrame then return L.CHAT end
    local active = (type(ChatFrameUtil) == "table" and ChatFrameUtil.GetActiveWindow) or ChatEdit_GetActiveWindow
    if type(active) == "function" and active() == box then return L.CHAT end
    if box.IsNumeric and box:IsNumeric() then return L.CODE end
    local lower = string.lower(name)
    for _, word in ipairs({ "search", "macro", "script", "code", "filter" }) do
        if string.find(lower, word, 1, true) then return L.CODE end
    end
    for _, word in ipairs({ "note", "sendmailbody", "letter" }) do
        if string.find(lower, word, 1, true) then return L.PLAIN end
    end
    local popup = string.match(name, "^(StaticPopup%d+)EditBox$")
    if popup then   -- a friend's or guild member's note is typed in a popup; names and amounts too
        local which = type(_G[popup]) == "table" and _G[popup].which
        return (type(which) == "string" and string.find(which, "NOTE", 1, true)) and L.PLAIN or L.CODE
    end
    if box.IsMultiLine and box:IsMultiLine() then return L.PLAIN end
    return L.CODE
end

local function Focused()
    if type(GetCurrentKeyBoardFocus) ~= "function" then return nil end
    local box = GetCurrentKeyBoardFocus()
    if box and box.GetObjectType and box:GetObjectType() == "EditBox" then return box end
    return nil
end

local function SetCell(tex, c)
    tex:SetColorTexture(c % 2, math.floor(c / 2) % 2, math.floor(c / 4) % 2, 1)
end

-- Only the cells whose colour changed are set again.
local function Paint(cells)
    for i = 1, L.CELLS do
        if drawn[i] ~= cells[i] then
            drawn[i] = cells[i]
            SetCell(textures[i], cells[i])
            if previewTextures[i] then SetCell(previewTextures[i], cells[i]) end
        end
    end
end

-- The state now, and the code for it. `losing`: the box whose OnEditFocusLost is running.
local function Compute(losing)
    local box = Focused()
    if box and box == losing then box = nil end
    local focus, text, atEnd = L.NONE, "", false
    if box then
        focus = Classify(box)
        text = box:GetText() or ""
        local cursor = box.GetCursorPosition and box:GetCursorPosition()
        atEnd = cursor == nil or cursor >= #text
    end
    local acf = acfLoaded and not (type(AutocorrectForeverDB) == "table" and AutocorrectForeverDB.enabled == false)
    state.focus, state.text, state.atEnd, state.acf = focus, text, atEnd, acf
    state.payload = L.Payload(focus, text, atEnd, acf)
    if box then last = { focus = focus, text = text, atEnd = atEnd, acf = acf, payload = state.payload } end
    Paint(L.Cells(state.payload))
end

-- Whatever goes wrong in here, typing must go on: the trouble is said once.
local function Safe(f, arg)
    local ok, problem = pcall(f, arg)
    if not ok and not L.problem then
        L.problem = tostring(problem)
        Say("something went wrong, so the code may be stale: " .. L.problem)
    end
end
local function Update(losing) Safe(Compute, losing) end
local function Changed() Update() end
local function Lost(box) Update(box) end

local function Hook(box)
    if type(box) ~= "table" or hooked[box] or not box.HookScript then return end
    hooked[box] = true
    pcall(box.HookScript, box, "OnEditFocusGained", Changed)
    pcall(box.HookScript, box, "OnEditFocusLost", Lost)
    pcall(box.HookScript, box, "OnTextChanged", Changed)
    pcall(box.HookScript, box, "OnCursorChanged", Changed)
end

-- The chat boxes now, and every box chat activates later (whisper windows, boxes made later).
local chatHooked = false
local function HookChat()
    for i = 1, (NUM_CHAT_WINDOWS or 10) do Hook(_G["ChatFrame" .. i .. "EditBox"]) end
    if chatHooked or type(hooksecurefunc) ~= "function" then return end
    if type(ChatFrameUtil) == "table" and type(ChatFrameUtil.ActivateChat) == "function" then
        chatHooked = pcall(hooksecurefunc, ChatFrameUtil, "ActivateChat", Hook)
    elseif type(ChatEdit_ActivateChat) == "function" then
        chatHooked = pcall(hooksecurefunc, "ChatEdit_ActivateChat", Hook)
    end
end

-- Every THROTTLE seconds: a box the hooks have not seen yet, or focus gone without an event.
local function Poll()
    local box = Focused()
    if box == lastFocus then return end
    lastFocus = box
    Hook(box)
    Compute()
end

-- One physical pixel in the frame's units (as Blizzard's PixelUtil and GamepadCompanion's strip).
local function PixelUnit()
    local h = GetPhysicalScreenSize and select(2, GetPhysicalScreenSize())
    if not h or h <= 0 then h = 768 end
    local scale = frame:GetEffectiveScale()
    if not scale or scale <= 0 then scale = 1 end
    return (768 / h) / scale
end

-- Cell k covers pixels x = 2k..2k+1, y = 0..1 from the top-left corner, at any UI scale or size.
local function Layout()
    local unit = PixelUnit() * CELL_PX
    frame:ClearAllPoints()
    frame:SetPoint("TOPLEFT", UIParent, "TOPLEFT", 0, 0)
    frame:SetSize(unit * L.CELLS, unit)
    for i, tex in ipairs(textures) do
        tex:ClearAllPoints()
        tex:SetPoint("TOPLEFT", frame, "TOPLEFT", (i - 1) * unit, 0)
        tex:SetSize(unit, unit)
    end
end

-- /wal test: the same cells, big, under the top of the screen. Off by default, not saved.
local function TogglePreview()
    if not preview then
        preview = CreateFrame("Frame", "WinAutocorrectLinkPreview", UIParent)
        preview:SetFrameStrata("TOOLTIP")
        preview:EnableMouse(false)
        preview:SetPoint("TOP", UIParent, "TOP", 0, -40)
        preview:SetSize(PREVIEW_PX * L.CELLS + 4, PREVIEW_PX + 4)
        local back = preview:CreateTexture(nil, "BACKGROUND")
        back:SetAllPoints(preview)
        back:SetColorTexture(0, 0, 0, 1)
        for i = 1, L.CELLS do
            local tex = preview:CreateTexture(nil, "ARTWORK")
            tex:SetSize(PREVIEW_PX, PREVIEW_PX)
            tex:SetPoint("LEFT", preview, "LEFT", 2 + (i - 1) * PREVIEW_PX, 0)
            if drawn[i] then SetCell(tex, drawn[i]) end
            previewTextures[i] = tex
        end
    else
        preview:SetShown(not preview:IsShown())
    end
    Say("preview " .. (preview:IsShown() and "on" or "off"))
end

local function Describe(s)
    return string.format("%s, %d characters, token hash %03X, cursor %s, Autocorrect Forever %s, code %s",
        KIND[s.focus], L.Utf8Length(s.text), L.Fnv1a32(L.LastToken(s.text)) % 4096,
        s.atEnd and "at the end" or "not at the end", s.acf and "on" or "off", L.Hex(s.payload))
end

SLASH_WINAUTOCORRECTLINK1 = "/wal"
SlashCmdList.WINAUTOCORRECTLINK = function(msg)
    local word = string.lower(string.match(msg or "", "^%s*(%S*)"))
    if word == "test" then return TogglePreview() end
    Update()
    Say("focus " .. Describe(state))
    if last and last.focus ~= state.focus then Say("last box: " .. Describe(last)) end
end

frame = CreateFrame("Frame", "WinAutocorrectLinkFrame", UIParent)
frame:SetFrameStrata("TOOLTIP")
frame:SetFrameLevel(10000)
frame:EnableMouse(false)
frame:SetScale(1)
if frame.SetIgnoreParentScale then frame:SetIgnoreParentScale(true) end
for i = 1, L.CELLS do
    local tex = frame:CreateTexture(nil, "OVERLAY")
    if tex.SetSnapToPixelGrid then tex:SetSnapToPixelGrid(false) end
    if tex.SetTexelSnappingBias then tex:SetTexelSnappingBias(0) end
    textures[i] = tex
end
frame:SetScript("OnUpdate", function(_, dt)
    elapsed = elapsed + dt
    if elapsed < THROTTLE then return end
    elapsed = 0
    Safe(Poll)
end)
frame:SetScript("OnEvent", function(_, event, name)
    if event == "ADDON_LOADED" then
        if name == "AutocorrectForever" then acfLoaded = true; Update() end
    elseif event == "PLAYER_LOGIN" then
        acfLoaded = IsAddOnLoaded("AutocorrectForever")
        HookChat()
        Layout()
        Update()
    else
        Layout()
    end
end)
frame:RegisterEvent("ADDON_LOADED")
frame:RegisterEvent("PLAYER_LOGIN")
frame:RegisterEvent("DISPLAY_SIZE_CHANGED")
frame:RegisterEvent("UI_SCALE_CHANGED")
HookChat()
Layout()
Update()
