--[[
引用の処理（citeproc）の結果を使い回す（octavo build が、引用の処理の前と後に1回ずつ置く）。

citeproc は文献が多いと時間がかかる（百数十件で 0.5 秒ほど）。原稿を少し直して組み直すとき、
引用（どの文献を、どの順に、どんな前置き・後書きで引くか）・.bib・CSL・メタデータが前と同じなら、
組んだ引用と書誌も前と同じになる。そこで:

  1回目（引用の処理の前）: それらから鍵を作り、メタデータ octavo-cite-key に置く。
         octavo-cite-cache のファイルに同じ鍵の結果があれば、引用の中身と書誌（#refs）を
         それで埋め、octavo-cite-done を立てる（引用の処理のフィルターは何もしない）。
  2回目（引用の処理の後）: 結果を octavo-cite-cache のファイルに書く。

結果は引用ごとに、引用そのもの（文献・前置き・後書き・形。位置は入れない）も添えて書く。
citefill.lua（プレビューで、直した回だけを組むとき）がそれで引く。

octavo-cite-cache が無ければ何もしない。octavo-cite-salt（Octavo が渡す。引用の処理の
フィルターの中身など）も鍵に入る。
]]

local stringify = pandoc.utils.stringify
local OURS = { ['octavo-cite-key'] = true, ['octavo-cite-done'] = true,
               ['octavo-cite-cache'] = true, ['octavo-cite-n'] = true }

local function read_file(path)
  local f = io.open(path, 'rb')
  if not f then return nil end
  local s = f:read('a')
  f:close()
  return s
end

local function as_list(v)
  if v == nil then return {} end
  if type(v) == 'table' and v.t == nil and #v > 0 then return v end
  if pandoc.utils.type(v) == 'List' then return v end
  return { v }
end

local function signature(doc)
  local parts = { 'octavo-citecache-2', tostring(PANDOC_VERSION) }
  local meta = {}
  for k, v in pairs(doc.meta) do
    if not OURS[k] then meta[k] = v end
  end
  table.insert(parts, pandoc.write(pandoc.Pandoc({}, meta), 'json'))
  for _, key in ipairs({ 'bibliography', 'csl' }) do
    for _, p in ipairs(as_list(doc.meta[key])) do
      table.insert(parts, pandoc.utils.sha1(read_file(stringify(p)) or ''))
    end
  end
  doc.blocks:walk({
    Cite = function(c)
      table.insert(parts, pandoc.write(pandoc.Pandoc({ pandoc.Plain({ pandoc.Cite({}, c.citations) }) }), 'json'))
    end,
  })
  return pandoc.utils.sha1(table.concat(parts, '\n'))
end

-- 引用の中身（文献・形・前置き・後書き）。文書の中の位置（注の番号など）は入れない
function cite_sig(c)
  local parts = {}
  for _, ci in ipairs(c.citations) do
    table.insert(parts, table.concat({ ci.id, ci.mode,
      pandoc.write(pandoc.Pandoc({ pandoc.Plain(ci.prefix) }), 'json'),
      pandoc.write(pandoc.Pandoc({ pandoc.Plain(ci.suffix) }), 'json') }, '\1'))
  end
  return table.concat(parts, '\2')
end

local function strip(doc)
  for k in pairs(OURS) do doc.meta[k] = nil end
  return doc
end

local function has_refs(blocks)
  local found = false
  blocks:walk({ Div = function(d) if d.identifier == 'refs' then found = true end end })
  return found
end

-- 書誌: 原稿に #refs の置き場所があれば、その中身（fill）。無ければ引用の処理が文書の終わりに
-- 足したもの（見出しと #refs。append）
local function load(doc, path)
  local key = signature(doc)
  doc.meta['octavo-cite-key'] = pandoc.MetaString(key)
  local had = has_refs(doc.blocks)
  if not had then doc.meta['octavo-cite-n'] = pandoc.MetaString(tostring(#doc.blocks)) end
  local text = read_file(path)
  if not text then return doc end
  local ok, cached = pcall(pandoc.read, text, 'json')
  if not ok or stringify(cached.meta['octavo-key'] or '') ~= key then return doc end
  local blocks = cached.blocks
  local refs = blocks[#blocks]
  local append = refs.classes:includes('append')
  if append == had then return doc end
  local i, n = 0, #blocks - 1
  local fits = true
  doc.blocks = doc.blocks:walk({
    Cite = function(c)
      i = i + 1
      if i > n then fits = false; return nil end
      c.content = blocks[i].content[1].content
      return c
    end,
    Div = function(d)
      if d.identifier == 'refs' and not append then
        d.content = refs.content
        return d
      end
    end,
  })
  if not fits or i ~= n then
    return doc       -- 合わない（起きないはず）: 引用の処理がすべて組み直す
  end
  if append then doc.blocks:extend(refs.content) end
  doc.meta['octavo-cite-done'] = pandoc.MetaBool(true)
  return doc
end

local function save(doc, path)
  local key = stringify(doc.meta['octavo-cite-key'])
  local blocks = {}
  doc.blocks:walk({
    Cite = function(c)
      table.insert(blocks, pandoc.Div({ pandoc.Plain(c.content) }, pandoc.Attr('', {}, { sig = cite_sig(c) })))
    end,
  })
  local refs
  if doc.meta['octavo-cite-n'] then
    local n0 = tonumber(stringify(doc.meta['octavo-cite-n']))
    local tail = {}
    for j = n0 + 1, #doc.blocks do table.insert(tail, doc.blocks[j]) end
    refs = pandoc.Div(tail, pandoc.Attr('', { 'append' }))
  else
    refs = pandoc.Div({}, pandoc.Attr('', { 'fill' }))
    doc.blocks:walk({
      Div = function(d) if d.identifier == 'refs' then refs.content = d.content end end,
    })
  end
  table.insert(blocks, refs)
  local f = io.open(path, 'wb')
  if f then
    f:write(pandoc.write(pandoc.Pandoc(blocks, { ['octavo-key'] = pandoc.MetaString(key) }), 'json'))
    f:close()
  end
  return doc
end

function Pandoc(doc)
  local path = doc.meta['octavo-cite-cache']
  if path == nil then return nil end
  path = stringify(path)
  if doc.meta['octavo-cite-key'] == nil then
    return load(doc, path)
  end
  if not doc.meta['octavo-cite-done'] then
    save(doc, path)
  end
  return strip(doc)
end
