#!/usr/bin/env ruby
# Prints the cells that the book's own build makes for each `jbo` and `gloss`
# line of an aligned interlinear gloss, one JSON object per line.
#
# The cells come from `table_row_by_words` in the vendored book's
# `scripts/gloss-cells.rb`, the function that the book's HTML and Markdown
# builds use. The jbotci-cll test `gloss_cells_match_the_book_script` runs this
# script and compares its output with the importer's cells.
#
# Usage: ruby gloss-cells-parity.rb BOOK_DIR
# It needs Ruby with Nokogiri, as the book's own build does.
require 'json'

book = File.expand_path(ARGV.fetch(0))
require File.join(book, 'scripts', 'chapter-lint')
require File.join(book, 'scripts', 'gloss-cells')

# Parse a chapter as the HTML build (`scripts/xml_preprocess.rb`) does: the
# `xml:lang` attributes keep their namespace, so `table_row_by_words` sees
# them and writes `--` as a no-break space inside a language span. The
# chapter lint removes namespaces, which hides `xml:lang` from that rule.
# The entity declarations and the line offset come from the chapter lint.
def parse_like_the_html_build(path)
  removed_lines = 0
  text = File.read(path, encoding: 'UTF-8').sub(/\A<\?xml.*?\?>/m) do |declaration|
    removed_lines = declaration.count("\n")
    ''
  end
  doc = Nokogiri::XML("#{ChapterLint::PREFIX}#{text}") { |config| config.strict.noent.nonet }
  [doc, ChapterLint::PREFIX_LINES - removed_lines]
end

Dir[File.join(book, 'chapters', '*.xml')].sort.each do |path|
  doc, line_offset = parse_like_the_html_build(path)
  doc.xpath('//interlinear-gloss').each do |gloss_node|
    rows = gloss_node.element_children
    # jbotci aligns a gloss when it has a `gloss` line.
    next unless rows.any? { |row| row.name == 'gloss' }

    rows.each do |row|
      next unless %w[jbo gloss].include?(row.name)

      # A detached copy, as the book's gloss lint makes: the helper replaces
      # its input node.
      copy = row.dup
      holder = Nokogiri::XML::Node.new('holder', row.document)
      holder.add_child(copy)
      cells = table_row_by_words(copy).element_children.map(&:text)
      puts JSON.generate(
        'file' => File.basename(path),
        'line' => row.line - line_offset,
        'kind' => row.name,
        'cells' => cells
      )
    end
  end
end
