#!/usr/bin/env python3
"""
Build a fixed global-metadata.dat from captured memory dumps.
Decrypts XOR-encrypted string sections in place and writes
magic+version at the start so IL2CPP tools can at least
recognize the file format.

Run dump-and-generate.py first to capture the data.
"""
import struct, sys, os
from pathlib import Path

BASE = 0x1E4  # 484 — file offset = header_value + BASE

def encrypt_section1(data):
    """Re-encrypt section 1 with rolling XOR key[i]=(0x0D-i)&0xFF"""
    return bytes((data[i] ^ ((0x0D - i) & 0xFF)) & 0xFF for i in range(len(data)))

def encrypt_section2(data):
    """Re-encrypt section 2 with rolling XOR key[i]=(i+0x5F)&0xFF"""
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
    if not captured.is_dir():
        print(f'Usage: {sys.argv[0]} <captured-dir>')
        print('  Run dump-and-generate.py first to capture metadata from game memory.')
        sys.exit(1)

    header_path = captured / 'header.bin'
    filebuf_path = captured / 'filebuf.bin'
    section1_path = captured / 'section1.bin'
    section2_path = captured / 'section2.bin'

    for p in [header_path, filebuf_path, section1_path, section2_path]:
        if not p.exists():
            print(f'Missing: {p}')
            sys.exit(1)

    header = header_path.read_bytes()
    filebuf = filebuf_path.read_bytes()
    section1 = section1_path.read_bytes()
    section2 = section2_path.read_bytes()

    print(f'Header:   {len(header)} bytes')
    print(f'FileBuf:  {len(filebuf)} bytes')
    print(f'Section1: {len(section1)} bytes (string table)')
    print(f'Section2: {len(section2)} bytes (string literal data)')

    header_vals = list(struct.unpack(f'<{len(header)//4}I', header))

    # Known header field positions (from disassembly of GameAssembly.dll)
    s1_offset_val = header_vals[31]    # 0x24750 - string table offset
    s1_count = header_vals[58]         # 639316 - string table size
    s2_offset_val = header_vals[118]   # 0xC08A4 - string literal data offset
    s2_count = header_vals[79]         # 2539988 - string literal data size

    # Locate encrypted sections in the file
    s1_file_off = find_section_in_file(filebuf, section1, encrypt_section1)
    s2_file_off = find_section_in_file(filebuf, section2, encrypt_section2)

    print(f'\nSection1 at file offset: 0x{s1_file_off:X} (expected 0x{s1_offset_val + BASE:X})')
    print(f'Section2 at file offset: 0x{s2_file_off:X} (expected 0x{s2_offset_val + BASE:X})')

    if s1_file_off < 0 or s2_file_off < 0:
        print('ERROR: Could not locate encrypted sections in file')
        sys.exit(1)

    # Build fixed file: original file with decrypted sections and standard header prefix
    result = bytearray(filebuf)

    # 1. Write standard magic + version at bytes 0-7
    struct.pack_into('<I', result, 0, 0xFAB11BAF)  # sanity
    struct.pack_into('<i', result, 4, 29)           # version

    # 2. Decrypt string sections in place
    for i in range(len(section1)):
        result[s1_file_off + i] = section1[i]
    for i in range(len(section2)):
        result[s2_file_off + i] = section2[i]

    # 3. Build a standard v29 header using known offsets
    # Standard header layout (each pair is offset, byte_count):
    #   [0] magic=0xFAB11BAF  [1] version=29
    #   [2] stringLiteralOffset  [3] stringLiteralSize
    #   [4] stringLiteralDataOffset  [5] stringLiteralDataSize
    #   [6] stringOffset  [7] stringSize
    #   [8] eventsOffset  [9] eventsSize
    #   ... (28 more pairs for v29, 32 total pairs)
    #
    # We know fields 2-7. For the rest, we use the game's header
    # offset values adjusted to absolute file positions.
    #
    # The game header has 162 int32 values. The standard header has 66.
    # We know the game header index → standard field for 4 entries.
    # For the rest, we need to build a mapping.

    # For now, write what we know into the standard header positions
    # This creates a PARTIALLY valid header that tools can attempt to read.

    # String literal index table: entries at file offset BASE + header[27]
    sl_offset = header_vals[27] + BASE  # 0x14E0 + 0x1E4 = 0x16C4
    # Count entries: each is 8 bytes {uint32 dataIdx, uint32 length}
    sl_count = 0
    pos = sl_offset
    while pos + 8 <= len(filebuf):
        idx, length = struct.unpack_from('<II', result, pos)  # use decrypted result
        if idx > s2_count or length > 100000:
            break
        sl_count += 1
        pos += 8
    sl_size = sl_count * 8

    print(f'\nStringLiteral: offset=0x{sl_offset:X}, {sl_count} entries, {sl_size} bytes')
    print(f'StringLiteralData: offset=0x{s2_file_off:X}, {s2_count} bytes')
    print(f'String: offset=0x{s1_file_off:X}, {s1_count} bytes')

    # Write the first 3 offset/size pairs into the standard header
    # bytes 8-11: stringLiteralOffset
    struct.pack_into('<I', result, 8, sl_offset)
    # bytes 12-15: stringLiteralSize
    struct.pack_into('<i', result, 12, sl_size)
    # bytes 16-19: stringLiteralDataOffset
    struct.pack_into('<I', result, 16, s2_file_off)
    # bytes 20-23: stringLiteralDataSize
    struct.pack_into('<i', result, 20, s2_count)
    # bytes 24-27: stringOffset
    struct.pack_into('<I', result, 24, s1_file_off)
    # bytes 28-31: stringSize
    struct.pack_into('<i', result, 28, s1_count)

    # For the remaining fields (events, properties, methods, etc.),
    # we write 0 offset and 0 size as placeholders.
    # This makes the file parseable for tools that only need strings.
    for i in range(32, 264, 4):
        struct.pack_into('<I', result, i, 0)

    # Save the output
    out_path = captured / 'fixed-global-metadata.dat'
    out_path.write_bytes(bytes(result))
    print(f'\nWritten: {out_path} ({len(result)} bytes)')

    # Verify strings are readable
    print('\nVerification:')
    magic = struct.unpack_from('<I', result, 0)[0]
    ver = struct.unpack_from('<i', result, 4)[0]
    print(f'  Magic: 0x{magic:08X} ({"OK" if magic == 0xFAB11BAF else "FAIL"})')
    print(f'  Version: {ver} ({"OK" if ver == 29 else "FAIL"})')

    # Check strings in the file
    for s in [b'Assembly-CSharp', b'System.Object', b'<Module>', b'HBEAKBIHANL']:
        pos = bytes(result).find(s)
        if pos >= 0:
            print(f'  Found "{s.decode()}" at 0x{pos:X}')
        else:
            print(f'  NOT FOUND: "{s.decode()}"')

    # Count string literals
    print(f'\n  String literals: {sl_count} entries')
    if sl_count > 0:
        # Read first few
        for i in range(min(5, sl_count)):
            idx, length = struct.unpack_from('<II', result, sl_offset + i * 8)
            if length > 0 and length < 1000:
                lit = result[s2_file_off + idx : s2_file_off + idx + length]
                try:
                    print(f'    [{i}] idx={idx} len={length}: "{lit.decode("utf-8")}"')
                except:
                    print(f'    [{i}] idx={idx} len={length}: (binary)')
            else:
                print(f'    [{i}] idx={idx} len={length}')

    # Also save the complete captured header analysis as JSON
    # for future header mapping work
    import json
    analysis = {
        'file_size': len(filebuf),
        'base_offset': BASE,
        'header_size': len(header),
        'header_values': header_vals,
        'known_mappings': {
            'stringOffset': {'game_index': 31, 'value': s1_offset_val, 'file_offset': s1_file_off},
            'stringSize': {'game_index': 58, 'value': s1_count},
            'stringLiteralDataOffset': {'game_index': 118, 'value': s2_offset_val, 'file_offset': s2_file_off},
            'stringLiteralDataSize': {'game_index': 79, 'value': s2_count},
            'stringLiteralOffset': {'game_index': 27, 'value': header_vals[27], 'file_offset': sl_offset},
        },
        'section_locations': {
            'string_table': {'file_offset': s1_file_off, 'size': s1_count},
            'string_literal_data': {'file_offset': s2_file_off, 'size': s2_count},
            'string_literal_index': {'file_offset': sl_offset, 'size': sl_size, 'entries': sl_count},
        }
    }
    analysis_path = captured / 'header-analysis.json'
    analysis_path.write_text(json.dumps(analysis, indent=2))
    print(f'\n  Header analysis saved to {analysis_path}')

    print('\nDone!')
    print('\nThe fixed file has valid magic/version and decrypted strings.')
    print('The remaining header fields (events, methods, types, etc.) are zeroed —')
    print('a full header mapping requires disassembling more of the game code or')
    print('brute-force testing table positions.')


if __name__ == '__main__':
    main()
