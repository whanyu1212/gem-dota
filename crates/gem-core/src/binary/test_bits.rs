//! Least-significant-bit first writer for synthetic replay packets.

#[derive(Default)]
pub(crate) struct Bits {
    pub(crate) bytes: Vec<u8>,
    pos: usize,
}

impl Bits {
    pub(crate) fn put(&mut self, value: u32, width: usize) {
        for bit in 0..width {
            if self.pos % 8 == 0 {
                self.bytes.push(0);
            }
            self.bytes[self.pos / 8] |= (((value >> bit) & 1) as u8) << (self.pos % 8);
            self.pos += 1;
        }
    }
}
