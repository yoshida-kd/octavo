--[[
--citeproc と同じ（octavo build が --citeproc の代わりに使う）。ただし名の略し方とデッキの引用の文脈を
メタデータで変えられる（下）。
citecache.lua が前の結果で埋めたとき（octavo-cite-done）は何もしない。
]]

-- ---- 名の略し方とデッキの引用の文脈（citeproc.lua と japanese.lua に同じものがある） ----
-- octavo-hyphen-initials = first: ハイフンでつないだ名（Chung-An）を1語として略す（C.）。
--   citeproc の前に名のハイフンを U+2011 に置き換え、後で引用と書誌の中だけ元に戻す。
--   octavo-hyphen-initials-except に挙げた文献のキーは逆（style なら first、first なら style）。
-- octavo-cite-context: そのキーも引いたものとして組み（nocite）、書誌一覧からは除く。
local NB_HYPHEN = '\u{2011}'
local NAME_ROLES = { 'author', 'editor', 'translator', 'container-author', 'collection-editor',
                     'composer', 'director', 'interviewer', 'recipient', 'reviewed-author',
                     'editorial-director', 'illustrator', 'original-author' }

local function octavo_keys(v)
  local out = {}
  if v then
    for k in pandoc.utils.stringify(v):gmatch('[^,%s]+') do out[k] = true end
  end
  return out
end

local function octavo_before_citeproc(doc)
  local context = octavo_keys(doc.meta['octavo-cite-context'])
  local added = {}
  if next(context) then
    local cited = {}
    doc:walk({ Cite = function(c) for _, x in ipairs(c.citations) do cited[x.id] = true end end })
    local extra = {}
    for k in pairs(context) do
      if not cited[k] then added[k] = true; table.insert(extra, k) end
    end
    table.sort(extra)
    if #extra > 0 then
      local cites = {}
      for _, k in ipairs(extra) do
        table.insert(cites, pandoc.Cite({ pandoc.Str('@' .. k) }, { pandoc.Citation(k, 'NormalCitation') }))
        table.insert(cites, pandoc.Space())
      end
      local had = doc.meta.nocite
      doc.meta.nocite = had and pandoc.MetaList({ had, pandoc.MetaInlines(cites) }) or pandoc.MetaInlines(cites)
    end
  end
  local mode = doc.meta['octavo-hyphen-initials'] and pandoc.utils.stringify(doc.meta['octavo-hyphen-initials'])
               or 'style'
  local except = octavo_keys(doc.meta['octavo-hyphen-initials-except'])
  if mode == 'first' or next(except) then
    local refs = pandoc.utils.references(doc)
    local changed = false
    local hide = { Str = function(s)
      if s.text:find('-', 1, true) then changed = true; return pandoc.Str((s.text:gsub('%-', NB_HYPHEN))) end
    end }
    for _, r in ipairs(refs) do
      if (mode == 'first') ~= (except[r.id] == true) then
        for _, role in ipairs(NAME_ROLES) do
          for _, n in ipairs(r[role] or {}) do
            if n.given then n.given = pandoc.Inlines(n.given):walk(hide) end
          end
        end
      end
    end
    if changed then
      doc.meta.references = refs
      doc.meta.bibliography = nil
    end
  end
  return doc, added
end

local function octavo_after_citeproc(doc, added)
  local show = { Str = function(s)
    if s.text:find(NB_HYPHEN, 1, true) then return pandoc.Str((s.text:gsub(NB_HYPHEN, '-'))) end
  end }
  return doc:walk({
    Cite = function(c) return c:walk(show) end,
    Div = function(d)
      local id = d.identifier
      if id:sub(1, 4) == 'ref-' and added[id:sub(5)] then return {} end
      if id == 'refs' or id:sub(1, 4) == 'ref-' then return d:walk(show) end
    end,
  })
end
-- ---- ここまで ----

function Pandoc(doc)
  if doc.meta['octavo-cite-done'] then return nil end
  local added
  doc, added = octavo_before_citeproc(doc)
  return octavo_after_citeproc(pandoc.utils.citeproc(doc), added)
end
