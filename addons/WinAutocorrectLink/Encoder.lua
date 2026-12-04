-- WinAutocorrect Link: the code's bits, cells and hash (WinAutocorrect's docs/WOW-LINK.md).
-- Pure Lua 5.1, no WoW API: tests/encoder.lua loads this file alone.
local L = _G.WinAutocorrectLink or {}
_G.WinAutocorrectLink = L

L.NONE, L.CHAT, L.PLAIN, L.CODE = 0, 1, 2, 3   -- the focus field
L.HEADER = { 5, 6, 3 }                         -- magenta, cyan, yellow
L.CELLS = 11

-- XOR of two bytes (Lua 5.1 has no bit operators).
local function Xor8(a, b)
    local r, bit = 0, 1
    for _ = 1, 8 do
        local x, y = a % 2, b % 2
        if x ~= y then r = r + bit end
        a, b, bit = (a - x) / 2, (b - y) / 2, bit * 2
    end
    return r
end

--- FNV-1a 32 over the bytes of `s`: h = (h XOR b) * 16777619 mod 2^32.
function L.Fnv1a32(s)
    local h = 2166136261
    for i = 1, #s do
        local low = h % 256
        h = h - low + Xor8(low, string.byte(s, i))
        -- 16777619 = 2^24 + 403: each part is exact in a double, so no bits are lost.
        h = ((h % 256) * 16777216 + h * 403) % 4294967296
    end
    return h
end

--- Characters in `s` (UTF-8 code points): every byte but the continuation bytes 0x80-0xBF.
function L.Utf8Length(s)
    local _, continuations = string.gsub(s, "[\128-\191]", "")
    return #s - continuations
end

--- The last token of `s`: the longest suffix with no space, tab or newline ("" after one).
function L.LastToken(s)
    return string.match(s, "[^ \t\n]*$")
end

--- The 24-bit payload: focus 0-3, the box's text, whether the cursor is at its end, whether
--- Autocorrect Forever is on. The command bit is a chat line starting with "/": chat boxes only.
function L.Payload(focus, text, cursorAtEnd, acf)
    text = text or ""
    local bits = focus % 4
    if cursorAtEnd then bits = bits + 4 end
    if focus == L.CHAT and string.sub(text, 1, 1) == "/" then bits = bits + 8 end
    if acf then bits = bits + 16 end
    bits = bits + (L.Utf8Length(text) % 64) * 32
    bits = bits + (L.Fnv1a32(L.LastToken(text)) % 4096) * 2048
    local v, ones = bits, 0
    while v > 0 do ones = ones + v % 2; v = (v - v % 2) / 2 end
    if ones % 2 == 1 then bits = bits + 8388608 end   -- bit 23: even parity over bits 0-22
    return bits
end

--- The 11 cell colours for a payload, 0-7 each: bit 0 red, bit 1 green, bit 2 blue.
function L.Cells(payload)
    local cells = { L.HEADER[1], L.HEADER[2], L.HEADER[3] }
    for k = 0, 7 do cells[4 + k] = math.floor(payload / 8 ^ k) % 8 end
    return cells
end

function L.Hex(payload) return string.format("%06X", payload) end
