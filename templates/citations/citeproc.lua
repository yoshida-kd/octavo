--[[
--citeproc と同じ（octavo build が、引用の処理の結果を使い回すときに --citeproc の代わりに使う）。
citecache.lua が前の結果で埋めたとき（octavo-cite-done）は何もしない。
]]

function Pandoc(doc)
  if doc.meta['octavo-cite-done'] then return nil end
  return pandoc.utils.citeproc(doc)
end
