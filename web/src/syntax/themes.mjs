// The two "iron" colour themes, shared by the landing page and the docs.
// Orange is reserved for compiler errors, so no token uses it.

const theme = (name, type, c) => ({
  name,
  type,
  colors: {
    'editor.background': c.bg,
    'editor.foreground': c.fg,
    'editor.selectionBackground': c.selection,
  },
  tokenColors: [
    { settings: { background: c.bg, foreground: c.fg } },
    { scope: ['comment'], settings: { foreground: c.comment } },
    {
      scope: ['keyword.declaration', 'keyword.control', 'keyword.modifier', 'variable.language'],
      settings: { foreground: c.keyword, fontStyle: 'bold' },
    },
    { scope: ['keyword.operator'], settings: { foreground: c.operator } },
    {
      scope: ['entity.name.type', 'support.type', 'constant.other.variant'],
      settings: { foreground: c.type },
    },
    { scope: ['entity.name.function', 'support.function'], settings: { foreground: c.function } },
    { scope: ['string', 'constant.numeric', 'constant.language'], settings: { foreground: c.literal } },
    {
      scope: ['constant.other.placeholder', 'constant.character.escape'],
      settings: { foreground: c.keyword },
    },
  ],
});

export const ironDark = theme('iron-dark', 'dark', {
  bg: '#092646',
  fg: '#d9e6f1',
  selection: '#2c5c8c',
  comment: '#8aa9c6',
  keyword: '#ffffff',
  operator: '#b3cbe0',
  type: '#8fd0f5',
  function: '#f1e3a8',
  literal: '#a9e0c3',
});

export const ironLight = theme('iron-light', 'light', {
  bg: '#e4edf5',
  fg: '#24415d',
  selection: '#b4d0ea',
  comment: '#53708b',
  keyword: '#0b2c50',
  operator: '#3f5f7d',
  type: '#0b5ba4',
  function: '#735400',
  literal: '#0d6846',
});
