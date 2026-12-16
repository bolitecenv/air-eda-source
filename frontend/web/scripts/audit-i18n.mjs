// Static review of untranslated UI literals. Run from frontend/web.
import ts from 'typescript';
import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';

const found = [];
function scan(dir) {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) {
      scan(path);
      continue;
    }
    if (!/\.(ts|tsx)$/.test(path) || /\.(test|d)\.ts/.test(path)) continue;
    const file = ts.createSourceFile(path, readFileSync(path, 'utf8'), ts.ScriptTarget.Latest, true);
    function visit(node) {
      const parent = node.parent;
      const jsx = ts.isJsxText(node);
      const literal = ts.isStringLiteralLike(node) || ts.isTemplateExpression(node);
      if (jsx || literal) {
        const text = (node.text ?? node.getText(file)).trim().replace(/\s+/g, ' ');
        const prop = ts.isJsxAttribute(parent) ? parent.name.getText(file) : '';
        const ui = jsx || /^(title|aria-label|placeholder|alt|label|hint|description)$/.test(prop);
        const call =
          ts.isCallExpression(parent) || ts.isNewExpression(parent) ? parent.expression.getText(file) : '';
        const error = /^(Error|alert|confirm|prompt|setError|setStatus|showToast|setFailure)$/.test(call);
        if ((ui || error) && /[ぁ-ゟァ-ヿ一-鿿]|[A-Za-z]{3}/.test(text)) {
          found.push({
            path,
            line: file.getLineAndCharacterOfPosition(node.getStart(file)).line + 1,
            kind: error ? 'message' : prop || 'text',
            text,
          });
        }
      }
      ts.forEachChild(node, visit);
    }
    visit(file);
  }
}
scan('src');
for (const row of found) console.log([row.path, row.line, row.kind, row.text].join('\t'));
