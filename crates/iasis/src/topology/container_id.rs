/// The Container ID in a BOS descriptor set (USB 3.2 §9.6.2.3).
pub(super) fn container_id(bos: &[u8]) -> Option<[u8; 16]> {
    let [5, 0x0f, low, high, ..] = *bos else {
        return None;
    };
    let mut capabilities = bos.get(5..usize::from(u16::from_le_bytes([low, high])))?;
    while let [length, 0x10, kind, ..] = *capabilities {
        let (capability, rest) = capabilities.split_at_checked(usize::from(length).max(3))?;
        if kind == 0x04 {
            let id: [u8; 16] = capability.get(4..)?.try_into().ok()?;
            return (id != [0; 16]).then_some(id);
        }
        capabilities = rest;
    }
    None
}
