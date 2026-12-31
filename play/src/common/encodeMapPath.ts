// Encode physical map names like Rust's map_storage::encode_path, preserving directory separators.
export function encodeMapPath(path: string): string {
    return encodeURIComponent(path)
        .replaceAll("%2F", "/")
        .replace(/[!'()*]/g, (char) => "%" + char.charCodeAt(0).toString(16).toUpperCase());
}
