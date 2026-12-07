-- 図のすぐ下の出典・注（`::: {.figure-note}`）を、図（figure 環境）の中へ移す。
-- Octavo は注を `::: {.octavo-figure-note}` にして渡す。図の中に入れておけば、浮動体の図が
-- 動いても注が離れず、ページをまたいで分かれることもない。題（\caption）の下に組むのは
-- latex/figure-note.tex の \octavofigurenote（図の終わりに注を出す）。
-- 図でないもの（表など）のあとの注は、小さい字の段落として、その場に置く。
local NOTE = 'octavo-figure-note'

local function is_note(b)
  return b and b.t == 'Div' and b.classes:includes(NOTE)
end

local function as_paragraphs(div)
  local out = pandoc.List({ pandoc.RawBlock('latex', '\\par\\begingroup\\octavofigurenotestyle') })
  out:extend(div.content)
  out:insert(pandoc.RawBlock('latex', '\\par\\endgroup'))
  return out
end

function Blocks(blocks)
  local out = pandoc.List()
  local i = 1
  while i <= #blocks do
    local b = blocks[i]
    local last = b.t == 'Figure' and b.content[#b.content]
    if last and (last.t == 'Plain' or last.t == 'Para') and is_note(blocks[i + 1]) then
      -- 図の中身にブロックを足すと、pandoc は小図（minipage）に分けてしまう。注は LaTeX に
      -- 書いてから、画像と同じ段落の終わりに置く
      local tex = pandoc.write(pandoc.Pandoc(blocks[i + 1].content), 'latex')
      last.content:insert(pandoc.RawInline('latex', '\\octavofigurenote{' .. tex .. '}'))
      out:insert(b)
      i = i + 2
    elseif is_note(b) then
      out:extend(as_paragraphs(b))
      i = i + 1
    else
      out:insert(b)
      i = i + 1
    end
  end
  return out
end
