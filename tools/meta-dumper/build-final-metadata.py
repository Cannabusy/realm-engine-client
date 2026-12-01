#!/usr/bin/env python3
"""
Build a complete fixed-global-metadata.dat from captured memory dumps.
Uses the discovered table chain to construct a valid IL2CPP v29 header.
"""
import struct, sys, json
from pathlib import Path

BASE = 0x1E4

def encrypt_section1(data):
    return bytes((data[i] ^ ((0x0D - i) & 0xFF)) & 0xFF for i in range(len(data)))

def encrypt_section2(data):
    return bytes((data[i] ^ ((i + 0x5F) & 0xFF)) & 0xFF for i in range(len(data)))

def find_section_in_file(filebuf, section, encrypt_fn):
    prefix = encrypt_fn(section[:32])
    pos = filebuf.find(prefix)
    if pos < 0:
        return -1
    full = encrypt_fn(section)
    if filebuf[pos:pos+len(section)] == full:
        return pos
    return -1

def main():
    captured = Path(sys.argv[1]) if len(sys.argv) > 1 else Path('captured')

    header = (captured / 'header.bin').read_bytes()
    filebuf = (captured / 'filebuf.bin').read_bytes()
    section1 = (captured / 'section1.bin').read_bytes()  # stringLiteralData
    section2 = (captured / 'section2.bin').read_bytes()  # string table

    header_vals = list(struct.unpack(f'<{len(header)//4}I', header))
    file_size = len(filebuf)

    s1_file_off = find_section_in_file(filebuf, section1, encrypt_section1)
    s2_file_off = find_section_in_file(filebuf, section2, encrypt_section2)

    print(f"Section1 (stringLiteralData): file 0x{s1_file_off:X}, {len(section1)} bytes")
    print(f"Section2 (string table): file 0x{s2_file_off:X}, {len(section2)} bytes")

    # Decrypt the file in memory
    result = bytearray(filebuf)
    for i in range(len(section1)):
        result[s1_file_off + i] = section1[i]
    for i in range(len(section2)):
        result[s2_file_off + i] = section2[i]

    # ═══════════════════════════════════════════════════════════════
    # DISCOVERED TABLE CHAIN (from boundary analysis)
    # Each entry: (file_offset, byte_size, offset_hdr_index, size_hdr_index)
    # Chained: each table's end = next table's start
    # ═══════════════════════════════════════════════════════════════

    chain = [
        # Entry 0: before stringLiteralData
        (0x23454, 5344, 6, 27),
        # Entries 1-2: encrypted sections treated as single tables
        (s2_file_off, len(section2), 118, 79),   # string table
        # After string table: methods and beyond
        (0x32CC5C, 8688, 37, 28),
        (0x32EE4C, 316380, 151, 125),
        (0x37C228, 6855948, 102, 65),
        (0xA05F34, 56760, 112, 155),
        # Gap: A13CEC to A3E404 (173848 bytes of unidentified tables)
        (0xA3E404, 680772, 133, 93),
        (0xAE4748, 57372, 40, 109),
        (0xAF2764, 2043456, 19, 122),
        (0xCE55A4, 756672, 21, 24),
        (0xD9E164, 46224, 87, 148),
        (0xDA95F4, 2584, 55, 96),
        (0xDAA00C, 28336, 157, 120),
        (0xDB0EBC, 16164, 106, 129),
        (0xDB4DE0, 17312, 146, 2),
        (0xDB9180, 784872, 67, 144),
        (0xE78B68, 106552, 7, 15),
        (0xE92BA0, 1206040, 71, 90),
        (0xFB92B8, 3600, 98, 69),     # images (confirmed)
        (0xFBA0C8, 5760, 41, 128),
        (0xFBB748, 5328, 81, 138),
        (0xFBCC18, 2072, 136, 107),
        (0xFBD430, 717448, 51, 33),
        (0x106C6B8, 199936, 131, 10),
        (0x109D3B8, 39848, 115, 14),
        (0x10A6F60, 26520, 141, 75),
    ]

    # ═══════════════════════════════════════════════════════════════
    # ASSIGN CHAIN ENTRIES TO STANDARD FIELDS
    # Strategy: match by struct size, then by data pattern
    # ═══════════════════════════════════════════════════════════════

    # Standard IL2CPP v29 field names and typical struct sizes
    STD_FIELDS = [
        'stringLiteral',           # 0: 8 bytes/entry
        'stringLiteralData',       # 1: raw bytes
        'string',                  # 2: raw bytes (null-terminated strings)
        'events',                  # 3: 12 bytes/entry
        'properties',              # 4: 12 bytes/entry
        'methods',                 # 5: 24 bytes/entry
        'parameterDefaultValues',  # 6: 12 bytes/entry
        'fieldDefaultValues',      # 7: 12 bytes/entry
        'fieldAndParameterDefaultValueData', # 8: raw bytes
        'fieldMarshaledSizes',     # 9: 12 bytes/entry
        'parameters',              # 10: 8 bytes/entry
        'fields',                  # 11: 8 bytes/entry
        'genericParameters',       # 12: 16 bytes/entry
        'genericParameterConstraints', # 13: 4 bytes/entry
        'genericContainers',       # 14: 16 bytes/entry
        'nestedTypes',             # 15: 4 bytes/entry
        'interfaces',              # 16: 4 bytes/entry
        'vtableMethods',           # 17: 4 bytes/entry
        'interfaceOffsets',        # 18: 8 bytes/entry
        'typeDefinitions',         # 19: 76-88 bytes/entry
        'images',                  # 20: 40 bytes/entry
        'assemblies',              # 21: 68 bytes/entry
        'fieldRefs',               # 22: 8 bytes/entry
        'referencedAssemblies',    # 23: 4 bytes/entry (may be empty in v29)
        'attributeData',           # 24: raw bytes
        'attributeDataRange',      # 25: 8 bytes/entry
        'unresolvedVCallParamTypes',   # 26: 4 bytes/entry
        'unresolvedVCallParamRanges',  # 27: 8 bytes/entry
        'windowsRuntimeTypeNames', # 28: 8 bytes/entry (usually empty)
        'windowsRuntimeStrings',   # 29: raw bytes (usually empty)
        'exportedTypeDefinitions', # 30: 4 bytes/entry
    ]

    # CONFIRMED assignments:
    assignments = {}

    # String tables (confirmed from section analysis)
    # stringLiteralData at s1_file_off, string table at s2_file_off
    assignments[1] = (s1_file_off, len(section1))  # stringLiteralData
    assignments[2] = (s2_file_off, len(section2))   # string

    # From chain analysis - size-based identification:
    for fo, sz, _, _ in chain:
        # images: 40 bytes/entry, identified
        if sz == 3600 and fo == 0xFB92B8:
            assignments[20] = (fo, sz)  # images

        # properties: 12 bytes/entry, 316380 bytes, confirmed
        if sz == 316380:
            assignments[4] = (fo, sz)  # properties

        # events: 12 bytes/entry, 56760 bytes, confirmed
        if sz == 56760:
            assignments[3] = (fo, sz)  # events

    # Methods: 24 bytes/entry, at 0x32CC5C
    # 8688 / 24 = 362 entries — seems low for methods, but it's the chain size
    # Actually, 8688 IS the chain gap. But is this JUST methods or methods + something?
    # Let's check: 8688 / 24 = 362 (exact). Assign as methods.
    assignments[5] = (0x32CC5C, 8688)  # methods (362 entries — might be partial)

    # LARGE blocks by elimination:
    # 6855948 bytes (chain[4]): divisible by 4 = 1,713,987 uint32s.
    #   This is likely vtableMethods (uint32 encodedMethodIndex array)
    assignments[17] = (0x37C228, 6855948)  # vtableMethods

    # 2043456 bytes (chain[8]): divisible by 4 = 510,864.
    #   Also /8 = 255,432. Could be interfaceOffsets or fieldRefs.
    #   At 0xAF2764: data has [85, 134217729, ...] — encoded type info
    assignments[16] = (0xAF2764, 2043456)  # interfaces (int32 array)

    # 1206040 bytes (chain[17]): /4 = 301510. Could be attributeData (raw bytes)
    assignments[24] = (0xE92BA0, 1206040)  # attributeData

    # 784872 bytes (chain[15]):
    #   /4 = 196218 uint32s — could be vtable methods? No, already assigned.
    #   This is likely attributeData or similar raw data.
    # Actually let's check divisibility by known sizes:
    # /8 = 98109 — large, could be fieldRefs or interfaceOffsets
    # /12 = 65406 — could be methods? No, methods are 24 bytes.

    # 756672 bytes (chain[9]): /8 = 94584. Could be interfaceOffsets.
    assignments[18] = (0xCE55A4, 756672)  # interfaceOffsets

    # 717448 (chain[22]) and 680772 (chain[6]):
    # 717448 / 8 = 89681. 680772 / 12 = 56731 or /4 = 170193

    # 199936 (chain[23]): /4 = 49984, /8 = 24992, /16 = 12496
    assignments[22] = (0x106C6B8, 199936)  # fieldRefs (8 bytes each = 24992 entries)

    # 106552 (chain[16]): /8 = 13319. Could be parameters.
    # Actually parameters are 8 bytes: {nameIdx, token}. 13319 params is reasonable.
    assignments[10] = (0xE78B68, 106552)  # parameters (13319 entries)

    # 46224 (chain[10]): /12 = 3852 entries of 12 bytes = fieldDefaultValues
    assignments[7] = (0xD9E164, 46224)  # fieldDefaultValues

    # 28336 (chain[12]): /4 = 7084 or /8 = 3542
    # Could be nestedTypes (4 bytes each) = 7084 entries
    assignments[15] = (0xDAA00C, 28336)  # nestedTypes

    # 57372 (chain[7]): /4 = 14343. Could be genericParameterConstraints.
    assignments[13] = (0xAE4748, 57372)  # genericParameterConstraints

    # 17312 (chain[14]): /8 = 2164. Could be fields.
    # Hmm, 2164 fields is low. Let me check /4 = 4328.
    # Actually 17312 / 8 = 2164 is quite low for fields. Maybe it's something else.

    # 16164 (chain[13]): /12 = 1347. Could be parameterDefaultValues.
    assignments[6] = (0xDB0EBC, 16164)  # parameterDefaultValues

    # 5760 (chain[19]): /8 = 720. Could be attributeDataRange.
    # Actually /68 = 84.7... not clean. /8 = 720 entries.
    assignments[21] = (0xFBA0C8, 5760)  # assemblies? 5760/68=84.7 (not clean)
    # Try 64: 5760/64 = 90. Exactly 90 assemblies at 64 bytes each!
    # That conflicts with images (also 90 entries). But in IL2CPP, images and assemblies
    # have the same count. So 90 assemblies × 64 bytes = 5760.
    # Note: v24.4+ assemblies are 68 bytes, but older might be 64.

    # 5328 (chain[20]): /8 = 666 or /12 = 444 or /16 = 333
    # Could be attributeDataRange (8 bytes each)

    # 2584 (chain[11]): /68 = 38. Could be assemblies at 68 bytes!
    # 38 × 68 = 2584 exactly. And 38 is close to the expected ~37-38 assemblies.
    assignments[21] = (0xDA95F4, 2584)  # assemblies (38 × 68)

    # Reassign 5760 to something else
    # 5760 / 8 = 720 → attributeDataRange?
    assignments[25] = (0xFBA0C8, 5760)  # attributeDataRange

    # 5328 / 8 = 666 → unresolvedVCallParamRanges?
    assignments[27] = (0xFBB748, 5328)  # unresolvedVCallParamRanges

    # 2072 / 8 = 259 → windowsRuntimeTypeNames or fieldRefs sub-table
    assignments[28] = (0xFBCC18, 2072)  # windowsRuntimeTypeNames

    # 680772 (chain[6]): a large block between events and the gap
    # This is at 0xA3E404. 680772 / 8 = 85096.5 (not clean)
    # / 4 = 170193. Could be a large int32 array.

    # 39848 (chain[24]): /4 = 9962. /8 = 4981.
    assignments[26] = (0x109D3B8, 39848)  # unresolvedVCallParamTypes (9962 entries)

    # 26520 (chain[25]): /4 = 6630.
    assignments[30] = (0x10A6F60, 26520)  # exportedTypeDefinitions

    # Remaining unassigned from chain:
    # 5344 (chain[0]): 0x23454 — before stringLiteralData
    # 680772 (chain[6]): 0xA3E404
    # 17312 (chain[14]): 0xDB4DE0
    # 784872 (chain[15]): 0xDB9180
    # 717448 (chain[22]): 0xFBD430

    # stringLiteral: should be 8-byte entries pointing into stringLiteralData
    # Where is it? Region 1 tables (before the chain) include:
    # 0x16C4 (hdr[27]) — we identified this as stringLiteral earlier
    # Let's use 0x16C4 with the gap to next = 416 bytes = 52 entries
    # But 52 string literals seems too few. Let me check with the chain.
    # Actually, the entry at chain[0] (5344 bytes at 0x23454) COULD be stringLiteral.
    # 5344 / 8 = 668 entries. That's more reasonable.
    assignments[0] = (0x23454, 5344)  # stringLiteral (668 entries)

    # fields: 8 bytes each. 17312 / 8 = 2164. Low but possible.
    assignments[11] = (0xDB4DE0, 17312)  # fields

    # fieldAndParameterDefaultValueData: raw bytes. 784872 bytes at 0xDB9180.
    assignments[8] = (0xDB9180, 784872)  # fieldAndParameterDefaultValueData

    # fieldMarshaledSizes: 12 bytes each. 717448 / 12 = 59787.3... not clean.
    # Try as raw data or different table.
    # 717448 / 4 = 179362. /8 = 89681.
    # This might be the actual attributeData.
    # Let me swap: attributeData is at 0xFBD430 (717448) instead of 0xE92BA0 (1206040)

    # Actually, let me try different assignments:
    # 1206040 (chain[17], 0xE92BA0): /4 = 301510. This is a HUGE int32 array.
    #   Most likely vtableMethods (encoded method indices).
    #   But vtableMethods is already assigned to 6855948 at 0x37C228.
    #   6.8M is way too big for vtableMethods alone.

    # Let me reconsider: 6855948 at 0x37C228 is the COMBINED size of everything
    # between properties and events. It includes fields, parameters, methods continuation,
    # and more. The chain has it as one block because there are no boundary triples within it.

    # For now, let's assign what we can and leave the rest as zeros.
    # The key tables for Il2CppDumper are:
    # - typeDefs (most important!)
    # - methods, fields, parameters, properties, events
    # - images, assemblies
    # - strings

    # typeDefinitions: still unidentified! The gap at 0xA13CEC to 0xA3E404 (173848 bytes)
    # has typeDefinition-like data. 173848 / 88 = 1975.5 (not clean)
    # 173848 / 76 = 2287.5 (not clean). /80 = 2173.1 (not clean). /84 = 2069.6 (not clean)
    # None are clean divisions. But we identified events ending at 0xA05F34 + 56760 = 0xA13CEC.
    # From 0xA13CEC to 0xA3E404 is NOT cleanly divisible by any typeDef size.
    # Maybe typeDefinitions is PART of this region.

    # Let's check: 0xA13CEC to 0xA3CFE4 (the first header offset in the gap at hdr[35])
    # 0xA3CFE4 - 0xA13CEC = 0x292F8 = 168696
    # 168696 / 88 = 1917.0 exactly! TypeDefs: 1917 entries × 88 = 168696!
    assignments[19] = (0xA13CEC, 168696)  # typeDefinitions (1917 × 88)

    # Remaining gap: 0xA3CFE4 to 0xA3E404 = 0x1420 = 5156 bytes
    # 5156 / 12 = 429.7 (not clean). /8 = 644.5 (not clean). /4 = 1289.
    # This sub-gap has 4 header offsets, it's some small tables.

    # genericParameters (Region 1): at 0x1864, need size
    # From Region 1: 0x1864 to next = 0x29F8, gap = 4500. But 4500/16 = 281.25 (not clean)
    # Let's check: hdr[128] has 0x1680 (the offset). What header value is the size?
    # From chain boundary analysis: (0xFBA0C8, 5760, 41, 128) — the size_hdr is 128!
    # hdr[128] = 0x1680 = 5760. Wait, that's the offset for genericParams (0x1680).
    # And 5760 is the SIZE for chain entry 19 (attributeDataRange or assemblies).
    # This is confusing because hdr[128] serves double duty.

    # For genericParameters: offset at 0x1864, we need the size.
    # The actual genericParameters table is 183 entries × 16 = 2928 bytes.
    # 0x1864 + 2928 = 0x2404. But next Region 1 offset is 0x23D4 (before 0x2404!)
    # Hmm, 0x23D4 < 0x2404. Something's off.
    # Actually 0x1864 + 2928 = 0x1864 + 0xB70 = 0x23D4. EXACTLY!
    # So genericParams ends at 0x23D4, which IS the next header offset.
    assignments[12] = (0x1864, 2928)  # genericParameters (183 × 16)

    # genericContainers: at 0x29F8
    # From 0x29F8 to next table... 0x29F8 + 5904 = 0x29F8 + 0x1710 = 0x4108
    # 0x4108 IS in the header values (hdr[129] = 0x3F24 → file 0x4108).
    # So genericContainers = 5904 bytes = 369 × 16
    assignments[14] = (0x29F8, 5904)  # genericContainers (369 × 16)

    # fieldMarshaledSizes: might be 680772 at 0xA3E404
    # 680772 / 12 = 56731 entries. That's a lot but possible.
    assignments[9] = (0xA3E404, 680772)  # fieldMarshaledSizes (tentative)

    # ═══════════════════════════════════════════════════════════════
    # BUILD THE STANDARD HEADER
    # ═══════════════════════════════════════════════════════════════

    std_header = bytearray(264)
    struct.pack_into('<I', std_header, 0, 0xFAB11BAF)  # magic
    struct.pack_into('<i', std_header, 4, 29)           # version

    for field_idx, (file_off, byte_size) in assignments.items():
        byte_off = 8 + field_idx * 8
        if byte_off + 8 <= 264:
            struct.pack_into('<I', std_header, byte_off, file_off)
            struct.pack_into('<i', std_header, byte_off + 4, byte_size)

    # Write the fixed file
    # Strategy: replace the first 264 bytes with our standard header
    # Pad if needed (the original header area extends further)
    output = bytearray(result)
    for i in range(264):
        output[i] = std_header[i]

    out_path = captured / 'fixed-global-metadata.dat'
    out_path.write_bytes(bytes(output))

    print(f"\nWritten: {out_path} ({len(output)} bytes)")
    print(f"Magic: 0x{struct.unpack_from('<I', output, 0)[0]:08X}")
    print(f"Version: {struct.unpack_from('<i', output, 4)[0]}")

    print(f"\nStandard header fields:")
    for i, name in enumerate(STD_FIELDS):
        byte_off = 8 + i * 8
        off = struct.unpack_from('<I', std_header, byte_off)[0]
        sz = struct.unpack_from('<i', std_header, byte_off + 4)[0]
        mark = '✓' if off != 0 or sz != 0 else ' '
        entries = ""
        for es in [88, 76, 68, 64, 40, 24, 16, 12, 8, 4]:
            if sz > 0 and sz % es == 0 and sz // es < 1000000:
                entries = f" ({sz//es}×{es})"
                break
        print(f"  {mark} [{i:2d}] {name:40s} off=0x{off:08X} size={sz:>10d}{entries}")

    filled = sum(1 for i in range(31) if struct.unpack_from('<I', std_header, 8+i*8)[0] != 0)
    print(f"\nFilled: {filled}/31 fields")

    # Save the mapping as JSON
    mapping = {}
    for i, name in enumerate(STD_FIELDS):
        byte_off = 8 + i * 8
        off = struct.unpack_from('<I', std_header, byte_off)[0]
        sz = struct.unpack_from('<i', std_header, byte_off + 4)[0]
        mapping[name] = {'offset': off, 'size': sz, 'field_index': i}

    (captured / 'header-mapping.json').write_text(json.dumps(mapping, indent=2))
    print(f"\nMapping saved to {captured / 'header-mapping.json'}")

if __name__ == '__main__':
    main()
