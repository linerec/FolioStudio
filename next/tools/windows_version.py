"""Brand the version strings shown by Windows Explorer and Task Manager."""
import ctypes as ct
import struct
from ctypes import wintypes as w


def align(size):
    return (size + 3) & ~3


def version_block(data, start, strings):
    length, value_length, kind = struct.unpack_from('<HHH', data, start)
    key_end = start + 6
    while data[key_end:key_end + 2] != b'\0\0':
        key_end += 2
    key = data[start + 6:key_end].decode('utf-16le')
    value_at = align(key_end + 2)
    value_end = value_at + value_length * (2 if kind == 1 else 1)
    value = data[value_at:value_end]
    if key in strings:
        value = (strings[key] + '\0').encode('utf-16le')
        value_length = len(value) // 2
    out = bytearray(data[start:value_at]) + value
    child = align(value_end)
    while child + 6 <= start + length:
        block, end = version_block(data, child, strings)
        out.extend(bytes(align(len(out)) - len(out)))
        out.extend(block)
        child = align(end)
    struct.pack_into('<HH', out, 0, len(out), value_length)
    return out, start + length


def brand_executable(path, product):
    kernel = ct.WinDLL('kernel32', use_last_error=True)
    def api(name, result, *args):
        fn = getattr(kernel, name)
        fn.restype, fn.argtypes = result, args
        def checked(*values):
            result = fn(*values)
            if not result:
                raise ct.WinError(ct.get_last_error())
            return result
        return checked

    ptr = ct.c_void_p
    module = api('LoadLibraryExW', ptr, w.LPCWSTR, ptr, w.DWORD)(path, None, 0x22)
    languages = []
    callback = ct.WINFUNCTYPE(w.BOOL, ptr, ptr, ptr, w.WORD, ct.c_ssize_t)
    @callback
    def collect(_module, _type, _name, language, _param):
        languages.append(language)
        return True

    blobs = {}
    try:
        api('EnumResourceLanguagesW', w.BOOL, ptr, ptr, ptr, callback, ct.c_ssize_t)(
            module, 16, 1, collect, 0)
        for language in languages:
            resource = api('FindResourceExW', ptr, ptr, ptr, ptr, w.WORD)(module, 16, 1, language)
            size = api('SizeofResource', w.DWORD, ptr, ptr)(module, resource)
            loaded = api('LoadResource', ptr, ptr, ptr)(module, resource)
            address = api('LockResource', ptr, ptr)(loaded)
            data = ct.string_at(address, size)
            block, _ = version_block(data, 0, {'ProductName': product, 'FileDescription': product,
                                                'OriginalFilename': product + '.exe', 'InternalName': product})
            blobs[language] = bytes(block)
    finally:
        api('FreeLibrary', w.BOOL, ptr)(module)
    update = api('BeginUpdateResourceW', ptr, w.LPCWSTR, w.BOOL)(path, False)
    end = api('EndUpdateResourceW', w.BOOL, ptr, w.BOOL)
    try:
        for language, blob in blobs.items():
            api('UpdateResourceW', w.BOOL, ptr, ptr, ptr, w.WORD, ptr, w.DWORD)(
                update, 16, 1, language, blob, len(blob))
    except BaseException:
        end(update, True)
        raise
    end(update, False)
