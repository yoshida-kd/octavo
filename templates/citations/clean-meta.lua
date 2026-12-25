-- The last filter of a Word file. pandoc writes every metadata field it does not know into the file's properties
-- (docProps/custom.xml): there stood where the citation style lies on this machine, with the user's name in it, also in
-- an anonymous build. What only the citations and Octavo needed goes; fields of the author's own stay.
local ours = { bibliography = true, csl = true, ['citation-style'] = true, ['link-citations'] = true, ['link-bibliography'] = true,
               nocite = true, ['reference-section-title'] = true, ['suppress-bibliography'] = true,
               ['notes-after-punctuation'] = true, ['citation-abbreviations'] = true }

function Meta(meta)
  for key in pairs(meta) do
    if ours[key] or key:match('^octavo%-') then meta[key] = nil end
  end
  return meta
end
