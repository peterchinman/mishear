# Possible enhancements

## Expand the same-root penalty with WordNet

The same-root penalty compares Snowball Porter2 stems. *Connect*,
*connected*, and *connection* share a stem. Porter2 gives distinct stems to
*restrain* and *restraint* and to *fly* and *flew*.
[Current stem lookup](../src/lexicon.rs)

Keep Porter2 and generate a lookup from Open English WordNet at build time.
Include direct derivation and inflection pairs that cross existing stem groups.
Use the stem groups on both ends of a pair so *restrained* and *restraints*
also match. Deduplicate matches before applying the per-word penalty. Direct
links limit accidental matches through words with multiple senses. [WordNet derivation
data](https://github.com/globalwordnet/english-wordnet/blob/2025-edition/src/yaml/entries-r.yaml#L36083-L36125)

Porter2 adds about **4.5 KB gzipped** to the optimized WebAssembly build.
Filtering the WordNet 2025 release against the browser's 65,136-word search
lexicon yielded 2,845 additional derivation pairs (**16.3 KB gzipped**) and
544 additional inflection pairs (**2.8 KB gzipped**). The pair tables would
add about **19 KB gzipped** to the browser download. The full WordNet XML is
11.4 MB gzipped. [WordNet 2025 release](https://github.com/globalwordnet/english-wordnet/releases/tag/2025-edition)
