#!/usr/bin/env python3
"""
extract-names.py — Extract type/method/field name mappings from fixed metadata.

Reads the fixed global-metadata.dat and produces:
  1. beebyte-map.h      — Updated BeeByte obfuscated→deobfuscated name map
  2. type-dump.txt       — Full type dump with methods and fields
  3. metadata-summary.json — Machine-readable summary for tooling

Usage:
  python extract-names.py [path/to/fixed-metadata.dat]

Defaults to tools/meta-dumper/captured/fixed-v31.dat
"""
import struct, re, json, sys, os
from collections import defaultdict

# --- Configuration ---
BEEBYTE_RE = re.compile(r'^[A-Z]{5,}$')
V31_METHOD_STRIDE = 36
V31_TYPEDEF_STRIDE = 88
V31_FIELD_STRIDE = 12

def load_metadata(path):
    with open(path, 'rb') as f:
        data = f.read()
    version = struct.unpack_from('<I', data, 4)[0]
    # Support both v29 (repacked, 32-byte methods) and v31 (original, 36-byte methods)
    if version == 29:
        method_stride = 32
        method_token_off = 20
    else:
        method_stride = 36
        method_token_off = 24
    return data, version, method_stride, method_token_off

def get_field(data, idx):
    return struct.unpack_from('<Ii', data, 8 + idx * 8)

class MetadataReader:
    def __init__(self, path):
        self.data, self.version, self.method_stride, self.method_token_off = load_metadata(path)
        self.str_off, self.str_sz = get_field(self.data, 2)
        self.td_off, self.td_sz = get_field(self.data, 19)
        self.meth_off, self.meth_sz = get_field(self.data, 5)
        self.fld_off, self.fld_sz = get_field(self.data, 11)
        self.evt_off, self.evt_sz = get_field(self.data, 3)
        self.prop_off, self.prop_sz = get_field(self.data, 4)

        self.td_count = self.td_sz // V31_TYPEDEF_STRIDE
        self.meth_count = self.meth_sz // self.method_stride
        self.fld_count = self.fld_sz // V31_FIELD_STRIDE

    def get_str(self, idx):
        if idx < 0 or idx >= self.str_sz:
            return None
        pos = self.str_off + idx
        end = self.data.find(b'\x00', pos, pos + 500)
        if end <= pos:
            return None
        try:
            return self.data[pos:end].decode('utf-8')
        except:
            return None

    def read_type(self, i):
        off = self.td_off + i * V31_TYPEDEF_STRIDE
        d = self.data
        return {
            'index': i,
            'nameIdx': struct.unpack_from('<I', d, off)[0],
            'nsIdx': struct.unpack_from('<I', d, off + 4)[0],
            'byvalTypeIdx': struct.unpack_from('<i', d, off + 8)[0],
            'declTypeIdx': struct.unpack_from('<i', d, off + 12)[0],
            'parentIdx': struct.unpack_from('<i', d, off + 16)[0],
            'elemTypeIdx': struct.unpack_from('<i', d, off + 20)[0],
            'genericContainerIdx': struct.unpack_from('<i', d, off + 24)[0],
            'flags': struct.unpack_from('<I', d, off + 28)[0],
            'fieldStart': struct.unpack_from('<i', d, off + 32)[0],
            'methodStart': struct.unpack_from('<i', d, off + 36)[0],
            'eventStart': struct.unpack_from('<i', d, off + 40)[0],
            'propertyStart': struct.unpack_from('<i', d, off + 44)[0],
            'nestedStart': struct.unpack_from('<i', d, off + 48)[0],
            'interfacesStart': struct.unpack_from('<i', d, off + 52)[0],
            'vtableStart': struct.unpack_from('<i', d, off + 56)[0],
            'ifaceOffsetsStart': struct.unpack_from('<i', d, off + 60)[0],
            'methodCount': struct.unpack_from('<H', d, off + 64)[0],
            'propertyCount': struct.unpack_from('<H', d, off + 66)[0],
            'fieldCount': struct.unpack_from('<H', d, off + 68)[0],
            'eventCount': struct.unpack_from('<H', d, off + 70)[0],
            'nestedCount': struct.unpack_from('<H', d, off + 72)[0],
            'vtableCount': struct.unpack_from('<H', d, off + 74)[0],
            'ifacesCount': struct.unpack_from('<H', d, off + 76)[0],
            'ifaceOffsetsCount': struct.unpack_from('<H', d, off + 78)[0],
            'token': struct.unpack_from('<I', d, off + 84)[0],
        }

    def read_method(self, i):
        off = self.meth_off + i * self.method_stride
        d = self.data
        return {
            'index': i,
            'nameIdx': struct.unpack_from('<I', d, off)[0],
            'declType': struct.unpack_from('<i', d, off + 4)[0],
            'returnType': struct.unpack_from('<i', d, off + 8)[0],
            'token': struct.unpack_from('<I', d, off + self.method_token_off)[0],
            'paramCount': struct.unpack_from('<H', d, off + self.method_stride - 2)[0],
        }

    def read_field(self, i):
        off = self.fld_off + i * V31_FIELD_STRIDE
        d = self.data
        return {
            'index': i,
            'nameIdx': struct.unpack_from('<I', d, off)[0],
            'typeIdx': struct.unpack_from('<i', d, off + 4)[0],
            'token': struct.unpack_from('<I', d, off + 8)[0],
        }

def main():
    # Find metadata file
    if len(sys.argv) > 1:
        meta_path = sys.argv[1]
    else:
        candidates = [
            'tools/meta-dumper/captured/fixed-v31.dat',
            'tools/global-metadata.decrypted.dat',
        ]
        meta_path = None
        for c in candidates:
            if os.path.exists(c):
                meta_path = c
                break
        if not meta_path:
            print("Usage: python extract-names.py <path/to/fixed-metadata.dat>")
            sys.exit(1)

    print(f"Reading metadata: {meta_path}")
    reader = MetadataReader(meta_path)
    print(f"Version: {reader.version}")
    print(f"Types: {reader.td_count}, Methods: {reader.meth_count}, Fields: {reader.fld_count}")

    # --- Build type index ---
    types = []
    for i in range(reader.td_count):
        td = reader.read_type(i)
        td['name'] = reader.get_str(td['nameIdx']) or f"_type_{i}"
        td['namespace'] = reader.get_str(td['nsIdx']) or ""
        td['is_beebyte'] = bool(BEEBYTE_RE.match(td['name']))
        types.append(td)

    # --- Build BeeByte map ---
    # For each obfuscated type, find if it's in a known namespace
    beebyte_map = {}  # obfuscated -> { namespace, deobfuscated_name (if known), methods, fields }

    for td in types:
        if td['is_beebyte']:
            # Try to find deobfuscated info from parent chain or namespace
            full_name = f"{td['namespace']}.{td['name']}" if td['namespace'] else td['name']

            # Collect methods
            methods = []
            for mi in range(td['methodStart'], td['methodStart'] + td['methodCount']):
                if 0 <= mi < reader.meth_count:
                    m = reader.read_method(mi)
                    mname = reader.get_str(m['nameIdx']) or ""
                    methods.append(mname)

            # Collect fields
            fields = []
            for fi in range(td['fieldStart'], td['fieldStart'] + td['fieldCount']):
                if 0 <= fi < reader.fld_count:
                    f = reader.read_field(fi)
                    fname = reader.get_str(f['nameIdx']) or ""
                    fields.append(fname)

            beebyte_map[td['name']] = {
                'namespace': td['namespace'],
                'methods': methods,
                'fields': fields,
                'index': td['index'],
            }

    # Also find NON-beebyte types in DecaGames namespace
    deca_types = {}
    for td in types:
        if td['namespace'] and 'DecaGames' in td['namespace']:
            full = f"{td['namespace']}.{td['name']}"
            methods = []
            for mi in range(td['methodStart'], td['methodStart'] + td['methodCount']):
                if 0 <= mi < reader.meth_count:
                    m = reader.read_method(mi)
                    mname = reader.get_str(m['nameIdx']) or ""
                    methods.append(mname)
            fields = []
            for fi in range(td['fieldStart'], td['fieldStart'] + td['fieldCount']):
                if 0 <= fi < reader.fld_count:
                    f = reader.read_field(fi)
                    fname = reader.get_str(f['nameIdx']) or ""
                    fields.append(fname)
            deca_types[full] = {
                'name': td['name'],
                'namespace': td['namespace'],
                'methods': methods,
                'fields': fields,
                'index': td['index'],
            }

    # --- Output 1: beebyte-map.h ---
    out_dir = os.path.dirname(meta_path) or '.'

    hdr_path = os.path.join(out_dir, 'beebyte-map.h')
    with open(hdr_path, 'w') as f:
        f.write("// Auto-generated BeeByte name map from metadata\n")
        f.write("// Format: { \"ObfuscatedName\", \"Namespace.ObfuscatedName\" }\n")
        f.write(f"// {len(beebyte_map)} obfuscated types, {len(deca_types)} named types\n")
        f.write("#pragma once\n\n")
        f.write("namespace BeeByte {\n")
        f.write("struct NameEntry { const char* obfuscated; const char* full_name; };\n\n")
        f.write("inline constexpr NameEntry typeMap[] = {\n")
        for name in sorted(beebyte_map.keys()):
            info = beebyte_map[name]
            full = f"{info['namespace']}.{name}" if info['namespace'] else name
            f.write(f'    {{"{name}", "{full}"}},\n')
        f.write("};\n\n")
        f.write("} // namespace BeeByte\n")
    print(f"\nWrote {hdr_path}")

    # --- Output 2: type-dump.txt ---
    dump_path = os.path.join(out_dir, 'type-dump.txt')
    with open(dump_path, 'w') as f:
        f.write(f"// RotMG Exalt metadata dump — {reader.td_count} types\n\n")
        for td in types:
            full = f"{td['namespace']}.{td['name']}" if td['namespace'] else td['name']
            f.write(f"// TypeDef #{td['index']} token=0x{td['token']:08X}\n")
            f.write(f"class {full} {{\n")

            # Fields
            for fi in range(td['fieldStart'], td['fieldStart'] + td['fieldCount']):
                if 0 <= fi < reader.fld_count:
                    fld = reader.read_field(fi)
                    fname = reader.get_str(fld['nameIdx']) or f"_field_{fi}"
                    f.write(f"    field {fname}; // token=0x{fld['token']:08X}\n")

            # Methods
            for mi in range(td['methodStart'], td['methodStart'] + td['methodCount']):
                if 0 <= mi < reader.meth_count:
                    m = reader.read_method(mi)
                    mname = reader.get_str(m['nameIdx']) or f"_method_{mi}"
                    f.write(f"    method {mname}({m['paramCount']} params); // token=0x{m['token']:08X}\n")

            f.write("}\n\n")
    print(f"Wrote {dump_path}")

    # --- Output 3: metadata-summary.json ---
    summary = {
        'version': reader.version,
        'types': reader.td_count,
        'methods': reader.meth_count,
        'fields': reader.fld_count,
        'beebyte_types': len(beebyte_map),
        'named_types': len(deca_types),
        'assemblies': [
            reader.get_str(struct.unpack_from('<i', reader.data,
                struct.unpack_from('<I', reader.data, 8 + 21*8)[0] + i * 64 + 16)[0])
            for i in range(struct.unpack_from('<i', reader.data, 12 + 21*8)[0] // 64)
        ],
    }
    json_path = os.path.join(out_dir, 'metadata-summary.json')
    with open(json_path, 'w') as f:
        json.dump(summary, f, indent=2)
    print(f"Wrote {json_path}")

    print(f"\n=== SUMMARY ===")
    print(f"BeeByte obfuscated types: {len(beebyte_map)}")
    print(f"Named (DecaGames.*) types: {len(deca_types)}")
    print(f"Total assemblies: {len(summary['assemblies'])}")

if __name__ == '__main__':
    main()
