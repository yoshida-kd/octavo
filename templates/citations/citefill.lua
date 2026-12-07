--[[
直した回だけを pandoc に通すとき（プレビュー）、引用の中身を前の結果で埋める。

前の結果は citecache.lua が書いたもの（octavo-cite-cache のファイル）。引用ごとに、引用そのもの
（文献・形・前置き・後書き）を添えてある。同じ引用が場所によって違う形に組まれていた（「同上」など）
ときや、前の結果に無い引用があれば、止める（octavo は文書全体を組み直す）。
]]

local stringify = pandoc.utils.stringify

-- citecache.lua の cite_sig と同じ
local function cite_sig(c)
  local parts = {}
  for _, ci in ipairs(c.citations) do
    table.insert(parts, table.concat({ ci.id, ci.mode,
      pandoc.write(pandoc.Pandoc({ pandoc.Plain(ci.prefix) }), 'json'),
      pandoc.write(pandoc.Pandoc({ pandoc.Plain(ci.suffix) }), 'json') }, '\1'))
  end
  return table.concat(parts, '\2')
end

function Pandoc(doc)
  local path = doc.meta['octavo-cite-cache']
  if path == nil then error('octavo-citefill: no cache') end
  local f = io.open(stringify(path), 'rb')
  if not f then error('octavo-citefill: no cache') end
  local text = f:read('a')
  f:close()
  local cached = pandoc.read(text, 'json')
  local known, twice = {}, {}
  for _, b in ipairs(cached.blocks) do
    local sig = b.attributes and b.attributes.sig
    if sig then
      local inl = b.content[1].content
      local json = pandoc.write(pandoc.Pandoc({ pandoc.Plain(inl) }), 'json')
      if known[sig] and known[sig].json ~= json then twice[sig] = true end
      known[sig] = { inl = inl, json = json }
    end
  end
  return doc:walk({
    Cite = function(c)
      local sig = cite_sig(c)
      if not known[sig] or twice[sig] then error('octavo-citefill: miss') end
      c.content = known[sig].inl
      return c
    end,
  })
end
