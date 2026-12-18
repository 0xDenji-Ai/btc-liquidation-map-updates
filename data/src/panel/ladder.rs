use serde::{Serialize,Deserialize};
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub enum ExchangeScope {
    #[default]
    Binance,
    Okx,
    Bybit,
    All,
}
impl ExchangeScope {
    pub const OPTIONS: [Self; 4] = [Self::Binance, Self::Okx, Self::Bybit, Self::All];
    pub fn key(self) -> &'static str {
        match self {
            Self::Binance => "Binance",
            Self::Okx => "OKX",
            Self::Bybit => "Bybit",
            Self::All => "All",
        }
    }
    pub fn has_curve(self) -> bool {
        matches!(self, Self::Binance | Self::All)
    }
}
impl std::fmt::Display for ExchangeScope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::All => "所有交易所",
            Self::Binance => "币安",
            _ => self.key(),
        })
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub enum LiquidationModel {
    #[default]
    CoinAnk,
    BinanceOi,
    CoinGlass,
    Consensus,
}

impl std::fmt::Display for LiquidationModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::CoinAnk => "CoinAnk",
            Self::CoinGlass => "CoinGlass",
            Self::Consensus => "混合对照",
            Self::BinanceOi => "币安 OI 本地估算",
        })
    }
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub enum PrintSize {
    Off,
    Ten,
    #[default]
    Fifty,
    Hundred,
    FiveHundred,
    Thousand,
}
impl PrintSize {
    pub const OPTIONS: [Self; 6] = [
        Self::Off,
        Self::Ten,
        Self::Fifty,
        Self::Hundred,
        Self::FiveHundred,
        Self::Thousand,
    ];
    pub fn minimum(self) -> u64 {
        match self {
            Self::Off => 0,
            Self::Ten => 100_000,
            Self::Fifty => 500_000,
            Self::Hundred => 1_000_000,
            Self::FiveHundred => 5_000_000,
            Self::Thousand => 10_000_000,
        }
    }
}
impl std::fmt::Display for PrintSize {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if *self == Self::Off {
            f.write_str("关")
        } else {
            write!(f, "≥{}万", self.minimum() / 10_000)
        }
    }
}

