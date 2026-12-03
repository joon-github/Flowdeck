(() => {
  'use strict'

  const node = (tag, text) => {
    const element = document.createElement(tag)
    if (text !== undefined) element.textContent = text
    return element
  }

  function inline(container, text) {
    const tokens = /(`[^`\n]+`|\*\*[^*\n]+\*\*|\[[^\]\n]+\]\(https?:\/\/[^\s)]+\))/g
    let offset = 0
    for (const match of text.matchAll(tokens)) {
      const token = match[0]
      container.append(text.slice(offset, match.index))
      if (token.startsWith('`')) container.append(node('code', token.slice(1, -1)))
      else if (token.startsWith('**')) container.append(node('strong', token.slice(2, -2)))
      else {
        const separator = token.indexOf('](')
        const link = node('a', token.slice(1, separator))
        link.href = token.slice(separator + 2, -1)
        link.target = '_blank'
        link.rel = 'noopener noreferrer'
        container.append(link)
      }
      offset = match.index + token.length
    }
    container.append(text.slice(offset))
  }

  function codeBlock(code, language) {
    const block = node('div')
    block.className = 'code-block'
    const heading = node('div')
    const copy = node('button', '복사')
    copy.type = 'button'
    copy.addEventListener('click', async () => {
      try {
        await navigator.clipboard.writeText(code)
        copy.textContent = '복사됨'
      } catch {
        copy.textContent = '복사 실패'
      }
    })
    heading.append(node('span', language || '코드'), copy)
    const pre = node('pre')
    pre.append(node('code', code))
    block.append(heading, pre)
    return block
  }

  function markdown(container, text) {
    const lines = text.split(/\r?\n/)
    const cells = (line) => line.trim().replace(/^\||\|$/g, '').split('|').map((cell) => cell.trim())
    let paragraph = []
    let list
    const flush = () => {
      if (!paragraph.length) return
      const p = node('p')
      inline(p, paragraph.join('\n'))
      container.append(p)
      paragraph = []
    }
    for (let index = 0; index < lines.length; index += 1) {
      const line = lines[index]
      const fence = /^\s*(`{3,}|~{3,})\s*([\w+-]*)\s*$/.exec(line)
      const heading = /^#{1,6}\s+(.+)$/.exec(line)
      const bullet = /^\s*([-+*]|\d+\.)\s+(.+)$/.exec(line)
      const columns = line.includes('|') ? cells(line) : []
      const divider = lines[index + 1]?.includes('|') ? cells(lines[index + 1]) : []
      if (!bullet) list = undefined
      if (fence) {
        flush()
        const marker = fence[1]
        const code = []
        while (index + 1 < lines.length) {
          index += 1
          const candidate = lines[index].trim()
          if (candidate.length >= marker.length && [...candidate].every((part) => part === marker[0])) break
          code.push(lines[index])
        }
        container.append(codeBlock(code.join('\n'), fence[2]))
      } else if (columns.length > 1 && divider.length === columns.length && divider.every((cell) => /^:?-{3,}:?$/.test(cell))) {
        flush()
        const wrap = node('div')
        wrap.className = 'table-scroll'
        const table = node('table')
        const addRow = (section, values, tag) => {
          const row = node('tr')
          for (const value of values) {
            const cell = node(tag)
            inline(cell, value)
            row.append(cell)
          }
          section.append(row)
        }
        const head = node('thead')
        const body = node('tbody')
        addRow(head, columns, 'th')
        index += 1
        while (lines[index + 1]?.includes('|')) {
          const values = cells(lines[index + 1])
          if (values.length !== columns.length) break
          index += 1
          addRow(body, values, 'td')
        }
        table.append(head, body)
        wrap.append(table)
        container.append(wrap)
      } else if (heading || line.startsWith('> ')) {
        flush()
        const block = node(heading ? 'h3' : 'blockquote')
        inline(block, heading ? heading[1] : line.slice(2))
        container.append(block)
      } else if (bullet) {
        flush()
        const tag = bullet[1].endsWith('.') ? 'OL' : 'UL'
        if (list?.tagName !== tag) {
          list = node(tag.toLowerCase())
          if (tag === 'OL') list.start = Number.parseInt(bullet[1], 10)
          container.append(list)
        }
        const item = node('li')
        inline(item, bullet[2])
        list.append(item)
      } else if (line.trim()) paragraph.push(line)
      else flush()
    }
    flush()
  }

  window.flowdeckChatMessage = (entry) => {
    const item = node('article')
    item.className = `message message-${entry.kind}`
    if (entry.kind === 'status') {
      item.textContent = entry.text
      return item
    }
    const body = node('div')
    body.className = 'message-body'
    if (entry.kind === 'assistant') {
      item.append(node('h2', 'Agent'))
      markdown(body, entry.text)
    } else {
      body.textContent = entry.text
      item.setAttribute('aria-label', '내 메시지')
    }
    item.append(body)
    return item
  }
})()
