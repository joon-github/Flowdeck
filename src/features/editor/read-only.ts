import { HighlightStyle, syntaxHighlighting } from '@codemirror/language'
import { Compartment, EditorState } from '@codemirror/state'
import type { Extension } from '@codemirror/state'
import { EditorView, highlightSpecialChars, lineNumbers } from '@codemirror/view'
import { tags } from '@lezer/highlight'

export const language = new Compartment()

const highlight = HighlightStyle.define([
  { tag: [tags.keyword, tags.operatorKeyword, tags.modifier, tags.definitionKeyword], class: 'gw-code-keyword' },
  { tag: [tags.string, tags.special(tags.string), tags.regexp], class: 'gw-code-string' },
  { tag: [tags.number, tags.bool, tags.null, tags.atom], class: 'gw-code-literal' },
  { tag: [tags.comment], class: 'gw-code-comment' },
  { tag: [tags.typeName, tags.className, tags.definition(tags.propertyName), tags.heading], class: 'gw-code-type' },
  { tag: [tags.function(tags.variableName), tags.function(tags.propertyName)], class: 'gw-code-function' },
])

const editorExtensions: Extension[] = [
  EditorState.lineSeparator.of('\n'),
  highlightSpecialChars(),
  lineNumbers(),
  syntaxHighlighting(highlight),
]

export function codeExtensions(label: string): Extension[] {
  return [
    ...editorExtensions,
    EditorView.contentAttributes.of({ tabIndex: '0', 'aria-label': label }),
    language.of([]),
  ]
}

export function readOnlyExtensions(label: string): Extension[] {
  return [EditorState.readOnly.of(true), EditorView.editable.of(false), ...codeExtensions(label)]
}

export async function fileLanguage(path: string): Promise<Extension> {
  const extension = path.slice(path.lastIndexOf('.') + 1).toLowerCase()
  switch (extension) {
    case 'js':
    case 'mjs':
    case 'cjs':
    case 'jsx':
    case 'ts':
    case 'tsx':
    case 'mts':
    case 'cts': {
      const { javascript } = await import('@codemirror/lang-javascript')
      return javascript({
        typescript: ['ts', 'tsx', 'mts', 'cts'].includes(extension),
        jsx: extension === 'jsx' || extension === 'tsx',
      })
    }
    case 'json':
      return (await import('@codemirror/lang-json')).json()
    case 'css':
      return (await import('@codemirror/lang-css')).css()
    case 'htm':
    case 'html':
      return (await import('@codemirror/lang-html')).html()
    case 'md':
    case 'markdown':
      return (await import('@codemirror/lang-markdown')).markdown()
    case 'py':
      return (await import('@codemirror/lang-python')).python()
    case 'rs':
      return (await import('@codemirror/lang-rust')).rust()
    default:
      return []
  }
}
