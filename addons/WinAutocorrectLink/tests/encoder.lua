-- Run from the addon folder: lua5.1 tests/encoder.lua [--write]
-- The encoder alone (no WoW API): FNV-1a, UTF-8 length, the last token, the bit layout, parity
-- and the cells, then tests/vectors.txt (--write regenerates it; without it the file must match).
local root = string.match(arg[0], "^(.*)[/\\]tests[/\\]") or "."
dofile(root .. "/Encoder.lua")
local L = WinAutocorrectLink
local function eq(actual, expected, label)
    assert(actual == expected, (label or "value") .. ": got " .. tostring(actual) .. ", wanted " .. tostring(expected))
end

-- FNV-1a 32 reference vectors.
eq(L.Fnv1a32(""), 2166136261, "fnv empty")          -- 0x811C9DC5
eq(L.Fnv1a32("a"), 3826002220, "fnv a")             -- 0xE40C292C
eq(L.Fnv1a32("foobar"), 3214735720, "fnv foobar")   -- 0xBF9CF968
eq(L.Fnv1a32("\255\254"), L.Fnv1a32("\255\254"), "fnv high bytes stable")
assert(L.Fnv1a32("\255") ~= L.Fnv1a32("\254"), "fnv tells high bytes apart")

eq(L.Utf8Length(""), 0, "utf8 empty")
eq(L.Utf8Length("hello"), 5, "utf8 ascii")
eq(L.Utf8Length("c'est ça"), 8, "utf8 two-byte")
eq(L.Utf8Length("日本語"), 3, "utf8 three-byte")
eq(L.Utf8Length("\240\159\152\128"), 1, "utf8 four-byte")

eq(L.LastToken(""), "", "token empty")
eq(L.LastToken("hello"), "hello", "token whole")
eq(L.LastToken("hello teh"), "teh", "token last word")
eq(L.LastToken("hello "), "", "token after space")
eq(L.LastToken("a\tb"), "b", "token after tab")
eq(L.LastToken("a\nb"), "b", "token after newline")
eq(L.LastToken("a,b"), "a,b", "token keeps punctuation")

-- Bit layout.
local function bit(payload, n) return math.floor(payload / 2 ^ n) % 2 end
local function field(payload, from, width) return math.floor(payload / 2 ^ from) % 2 ^ width end
local p = L.Payload(L.CHAT, "", false, false)
eq(field(p, 0, 2), 1, "focus chat")
eq(bit(p, 2), 0, "cursor not at end")
eq(bit(p, 3), 0, "no command")
eq(bit(p, 4), 0, "no acf")
eq(field(p, 5, 6), 0, "length 0")
eq(field(p, 11, 12), 2166136261 % 4096, "hash of nothing")   -- 0xDC5
eq(p, 7219201, "chat empty payload")                           -- 0x6E2801, parity even already
p = L.Payload(L.PLAIN, "hello teh", true, true)
eq(field(p, 0, 2), 2, "focus plain")
eq(bit(p, 2), 1, "cursor at end")
eq(bit(p, 4), 1, "acf on")
eq(field(p, 5, 6), 9, "length 9")
eq(field(p, 11, 12), L.Fnv1a32("teh") % 4096, "hash of last token")
eq(bit(L.Payload(L.CHAT, "/dance", true, false), 3), 1, "command in chat")
eq(bit(L.Payload(L.PLAIN, "/dance", true, false), 3), 0, "a slash in a plain box is no command")
eq(bit(L.Payload(L.CODE, "/dance", true, false), 3), 0, "a slash in a code box is no command")
eq(field(L.Payload(L.CHAT, string.rep("a", 70), true, false), 5, 6), 6, "length mod 64")
eq(field(L.Payload(L.CHAT, "c'est ça", true, false), 5, 6), 8, "length in characters")
eq(L.Payload(L.NONE, "", false, false), L.Payload(0, nil, false, false), "nil text is empty text")
assert(L.Payload(L.CHAT, "hello", true, false) < 2 ^ 24, "24 bits")

-- Parity: every payload has an even number of set bits over 0-23.
local samples = { "", "a", "hello teh", "/dance", "c'est ça", string.rep("x", 63), "ab cd ef", "日本" }
for _, text in ipairs(samples) do
    for focus = 0, 3 do
        for _, atEnd in ipairs({ true, false }) do
            for _, acf in ipairs({ true, false }) do
                local v, ones = L.Payload(focus, text, atEnd, acf), 0
                for n = 0, 23 do ones = ones + bit(v, n) end
                eq(ones % 2, 0, "parity for " .. text)
            end
        end
    end
end

-- Cells.
local cells = L.Cells(L.Payload(L.CHAT, "", false, false))   -- 0x6E2801
eq(#cells, 11, "eleven cells")
eq(cells[1], 5, "magenta"); eq(cells[2], 6, "cyan"); eq(cells[3], 3, "yellow")
-- 0x6E2801 = octal 33424001: groups of 3 bits from bit 0 are 1,0,0,4,2,4,3,3
eq(table.concat(cells, ""), "56310042433", "cells of 0x6E2801")
eq(L.Hex(7219201), "6E2801", "hex")
for i = 4, 11 do assert(cells[i] >= 0 and cells[i] <= 7, "cell range") end

-- tests/vectors.txt: text (tab, newline and backslash escaped), focus, cursor_at_end, payload
-- hex, the 11 colours. Autocorrect Forever off in every vector (bit 4 clear).
local cases = {
    { "", 0, 0 }, { "", 1, 1 }, { "", 2, 0 }, { "", 3, 1 },
    { "hello", 1, 1 }, { "hello ", 1, 1 }, { "hello teh", 1, 1 }, { "hello teh", 1, 0 },
    { "teh", 1, 1 }, { "/dance", 1, 1 }, { "/dance", 2, 1 }, { "/w Orvanith teh", 1, 1 },
    { "c'est ca", 1, 1 }, { "c'est ça", 1, 1 }, { "héllo wörld", 2, 1 }, { "日本語 テスト", 1, 1 },
    { "a\tb", 1, 1 }, { "tab\t", 1, 1 }, { "line one\nline two", 2, 1 }, { "x", 2, 0 },
    { string.rep("a", 63), 1, 1 }, { string.rep("a", 64), 1, 1 }, { string.rep("ab ", 23) .. "cd", 1, 1 },
    { "SELECT * FROM macros", 3, 1 }, { "[Thunderfury, Blessed Blade of the Windseeker]", 1, 1 },
    { "foobar", 1, 1 }, { "the quick brown fox jumps over the lazy dog", 2, 1 }, { "  ", 1, 1 },
}
local function escape(text)
    return (string.gsub(text, "[\\\t\n]", { ["\\"] = "\\\\", ["\t"] = "\\t", ["\n"] = "\\n" }))
end
local lines = {
    "# WinAutocorrect Link test vectors (docs/WOW-LINK.md). Fields separated by one tab:",
    "# text (\\t tab, \\n newline, \\\\ backslash; UTF-8), focus 0-3, cursor_at_end 0/1, payload hex (24 bits),",
    "# the 11 cell colours 0-7 (bit 0 red, 1 green, 2 blue). Autocorrect Forever bit (4) is 0 in all of them.",
    "# Generated by tests/encoder.lua --write.",
}
for _, c in ipairs(cases) do
    local payload = L.Payload(c[2], c[1], c[3] == 1, false)
    lines[#lines + 1] = table.concat({ escape(c[1]), c[2], c[3], L.Hex(payload), table.concat(L.Cells(payload), "") }, "\t")
end
local content = table.concat(lines, "\n") .. "\n"
local path = root .. "/tests/vectors.txt"
if arg[1] == "--write" then
    local f = assert(io.open(path, "wb"))
    f:write(content)
    f:close()
    print("wrote " .. path)
else
    local f = assert(io.open(path, "rb"), "tests/vectors.txt missing: run with --write")
    local existing = f:read("*a")
    f:close()
    assert(existing == content, "tests/vectors.txt differs from the encoder: run with --write and look at the diff")
end
print("PASS encoder: FNV-1a, UTF-8 length, last token, bits, parity, cells, " .. #cases .. " vectors")
