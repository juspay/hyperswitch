pub trait Conversion {
    type DstType;
    type NewDstType;
    fn convert(self) -> Self::DstType;
    fn construct_new(self) -> Self::NewDstType;
    fn convert_back(item: Self::DstType) -> Self
    where
        Self: Sized;
}
