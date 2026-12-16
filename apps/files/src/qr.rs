//! A QR code, only as much of it as an address needs: version 3 (29×29), error correction L, mask 0.

pub const SIZE: usize = 29;
/// The longest text that fits.
pub const CAPACITY: usize = 53;

const DATA: usize = 55;
const CHECK: usize = 15;

/// Product in the field the standard uses, GF(256) modulo 0x11D.
fn mul(a: u8, b: u8) -> u8 {
    (0..8).rev().fold(0, |z, i| (z << 1) ^ ((z >> 7) * 0x1D) ^ (((b >> i) & 1) * a))
}

/// The bytes of the symbol: the text, filled up to `DATA`, and its Reed-Solomon check.
fn codewords(text: &[u8]) -> [u8; DATA + CHECK] {
    let mut out = [0u8; DATA + CHECK];
    // 4 bits of mode (bytes), 8 of length, the text and 4 of end: all shifted half a byte.
    let bytes: Vec<u8> = std::iter::once(text.len() as u8).chain(text.iter().copied()).collect();
    out[0] = 0x40 | (bytes[0] >> 4);
    for (i, &b) in bytes.iter().enumerate() {
        out[i + 1] = (b << 4) | (bytes.get(i + 1).map_or(0, |n| n >> 4));
    }
    for (i, pad) in out[bytes.len() + 1..DATA].iter_mut().enumerate() {
        *pad = if i % 2 == 0 { 0xEC } else { 0x11 };
    }
    let mut divisor = [0u8; CHECK];
    divisor[CHECK - 1] = 1;
    let mut root = 1;
    for _ in 0..CHECK {
        for j in 0..CHECK {
            divisor[j] = mul(divisor[j], root) ^ divisor.get(j + 1).copied().unwrap_or(0);
        }
        root = mul(root, 2);
    }
    let mut rest = [0u8; CHECK];
    for &b in &out[..DATA] {
        let factor = b ^ rest[0];
        rest.rotate_left(1);
        rest[CHECK - 1] = 0;
        for (r, &d) in rest.iter_mut().zip(&divisor) {
            *r ^= mul(d, factor);
        }
    }
    out[DATA..].copy_from_slice(&rest);
    out
}

/// The dark modules, by row and column. `None` if the text does not fit.
pub fn encode(text: &str) -> Option<[[bool; SIZE]; SIZE]> {
    if text.len() > CAPACITY {
        return None;
    }
    // Fixed patterns first; what is left empty takes the data.
    let mut grid = [[None::<bool>; SIZE]; SIZE];
    let mut set = |x: usize, y: usize, dark: bool| grid[y][x] = Some(dark);
    for i in 0..SIZE {
        set(6, i, i % 2 == 0);
        set(i, 6, i % 2 == 0);
    }
    // The three corner squares, with their white border.
    for (cx, cy) in [(3, 3), (SIZE as i32 - 4, 3), (3, SIZE as i32 - 4)] {
        for (dx, dy) in (-4..=4).flat_map(|dy| (-4..=4).map(move |dx: i32| (dx, dy))) {
            let (x, y, ring) = (cx + dx, cy + dy, dx.abs().max(dy.abs()));
            if (0..SIZE as i32).contains(&x) && (0..SIZE as i32).contains(&y) {
                set(x as usize, y as usize, ring != 2 && ring != 4);
            }
        }
    }
    // The small alignment square.
    for (x, y) in (20..=24).flat_map(|y: usize| (20..=24).map(move |x: usize| (x, y))) {
        set(x, y, x.abs_diff(22).max(y.abs_diff(22)) != 1);
    }
    // Which correction and mask were used (L and 0), written twice.
    let format = |i: usize| (0x77C4 >> i) & 1 == 1;
    for i in 0..15 {
        let (x, y) = match i {
            0..=5 => (8, i),
            6 => (8, 7),
            7 => (8, 8),
            8 => (7, 8),
            _ => (14 - i, 8),
        };
        set(x, y, format(i));
        let (x, y) = if i < 8 { (SIZE - 1 - i, 8) } else { (8, SIZE - 15 + i) };
        set(x, y, format(i));
    }
    set(8, SIZE - 8, true);

    // The data goes up and down in columns of two, from the right, skipping the timing column.
    let bytes = codewords(text.as_bytes());
    let mut bits = bytes.iter().flat_map(|b| (0..8).rev().map(move |i| (b >> i) & 1 == 1));
    let mut out = [[false; SIZE]; SIZE];
    for (pair, right) in (1..SIZE).rev().step_by(2).map(|r| if r <= 6 { r - 1 } else { r }).enumerate() {
        for step in 0..SIZE {
            let y = if pair % 2 == 0 { SIZE - 1 - step } else { step };
            for x in [right, right - 1] {
                out[y][x] = grid[y][x].unwrap_or_else(|| bits.next().unwrap_or(false) ^ ((x + y) % 2 == 0));
            }
        }
    }
    // The timing column is not visited above.
    for y in 0..SIZE {
        out[y][6] = grid[y][6].unwrap_or(false);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Checked module by module against the `qrcodegen` library when this was written.
    #[test]
    fn matches_the_reference() {
        let code = encode("http://192.168.0.10:50000/0123456789abcdef").unwrap();
        let rows: Vec<u32> = code.iter().map(|r| r.iter().fold(0, |n, &d| (n << 1) | u32::from(d))).collect();
        assert_eq!(rows, REFERENCE);
        assert!(encode(&"x".repeat(CAPACITY)).is_some() && encode(&"x".repeat(CAPACITY + 1)).is_none());
    }

    const REFERENCE: [u32; SIZE] = [0x1fc9637f, 0x1047ba41, 0x175d155d, 0x174e535d, 0x1744735d, 0x10482b41, 0x1fd5557f, 0x001dab00, 0x1df6acc4, 0x17268c69,
        0x0848c5f7, 0x1da2d8ea, 0x17c18e6b, 0x1623806d, 0x125f1903, 0x0c919e9a, 0x0a7e8c43, 0x0e868ce5, 0x11e4048b, 0x0da2faea,
        0x10f58df0, 0x001f8d17, 0x1fd3975b, 0x1059bf1b, 0x17524df8, 0x17460f9b, 0x17508e9d, 0x10520b8a, 0x1fdd0d4b];
}
